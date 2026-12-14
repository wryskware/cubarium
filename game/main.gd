extends Node
## **The app shell** (package C of design/handoffs/godot-direction-2026-10-07.md): the live
## world through a `WorldView`, the pause menu, save slots, the new-world picker, the
## tabbed page (Field guide / Populations / Settings) and the animal inspect panel. Rust is the simulation (`CubariumSession`); this file owns the
## flow between screens and the one reader of the session's notices.
##
## Start-up opens the main screen (the title on the world, ui/main_screen.tscn, shown by the
## pause menu while no world runs). Continue opens the latest attached autosave; --new opens the picker.
## A load (Continue, a slot's Load, a founded new world) shows the loading screen
## (ui/loading_screen.tscn, UI-LOAD) over everything from the moment it is asked for until the
## new world's first frame is drawn; it takes every input meanwhile, and a failed load clears
## it, back to the screen it was asked from, with the reason in a notice.
## Esc: closes a dialog, then the open screen, then the inspect panel, then toggles the
## pause menu. Esc never quits; only the menu's Quit does. Gamepad: Start toggles the
## menu, B goes back, Select (or P) pauses the world without a menu. Backslash (\) opens the dev
## metrics panel over the running world (the pause menu's Dev metrics opens it too); back,
## Esc or backslash again closes it. G or the pad's Y opens the tabbed page on the Field guide (the
## pause menu's Field guide and Settings open it on that tab); back or Esc closes it, to
## the pause menu when it came from there; inside, LB / RB (or Q / E) switch tabs and Y
## is Show in world. Only the pause menu pauses the world: from it the tabbed page
## resumes the world (unless the player paused it), and back to the menu pauses it again.
## A click on an animal opens the inspect panel and leaves the camera where it is; the panel's
## Follow (or F) follows the animal, and again (or a pan) stops (CAM-FOLLOW).
##
## **Colony mode** (ORDERS-UI-SHELL): on while the running world has colonists, or by the dev
## toggle (Shift + backquote, ui/colony/colony_bindings.gd). It turns the free camera on and shows the colony
## HUD (ui/colony/colony_hud.gd), which takes the world view's input first; Esc closes its
## ring or disarms its brush before anything else here. Off, today's view is untouched.
##
## Command line (after `--`): `--saves DIR` (the slots' root, default `user://saves`),
## `--no-autoload` (accepted for older launchers; startup always waits), `--new` (open the picker at start-up),
## `--antialiasing off|smooth|four_samples`, `--render-scale 100|67|50`,
## `--sun-shadows map|traced` (override the stored choice for this launch), `--screensaver [SAVE]` (see below).
##
## **Screensaver mode** (`--screensaver`): fullscreen, and straight into a running world with no
## title menu: the save Continue would open, or SAVE, a slot name under the saves root or a save
## folder's path (its parent folder becomes the saves root for the run). The cursor hides while
## the mouse rests. Everything else is the normal app: Esc opens the menu, and quitting (the
## menu, closing the window, SIGTERM or SIGINT) saves the world into its autosave first. With
## no save to resume, or one that fails to load, it stays on the title menu with a notice.

const WindowFit := preload("res://ui/window_fit.gd")
const WorldViews := preload("res://ui/world_views.gd")
const Saves := preload("res://ui/saves.gd")
const PauseMenu := preload("res://ui/pause_menu.tscn")
const SaveSlots := preload("res://ui/save_slots.tscn")
const NewWorld := preload("res://ui/new_world.tscn")
const MapEditor := preload("res://ui/map_editor.tscn")
const InspectPanel := preload("res://ui/inspect_panel.tscn")
const MetricsPanel := preload("res://ui/dev/metrics_panel.gd")
const DevPanel := preload("res://ui/dev/dev_panel.gd")
const DotFont := preload("res://ui/neon/dot_font.gd")
const TabbedPage := preload("res://ui/tabbed_page/tabbed_page.tscn")
const Dialog := preload("res://ui/dialog.tscn")
const SummonPage := preload("res://ui/summon_page.tscn")
const Notices := preload("res://ui/notices.tscn")
const PausedBadge := preload("res://ui/paused_badge.tscn")
const BusyPanel := preload("res://ui/busy_panel.tscn")
const LoadingScreen := preload("res://ui/loading_screen.tscn")
const LoadBar := preload("res://ui/load_bar.gd")
const SaveAI := preload("res://ui/save_ai.gd")
const SaveCamera := preload("res://ui/save_camera.gd")
const ColonyHudScene := preload("res://ui/colony/colony_hud.tscn")
const TopBarScene := preload("res://ui/top_bar.tscn")
const ColonyBindings := preload("res://ui/colony/colony_bindings.gd")
## The animal panel in colony mode (round 5 option F): its left edge and width, and the room
## kept under it for the notices.
const COLONY_EDGE := 24.0
const COLONY_INSPECT_LEFT := 24.0
const COLONY_INSPECT_W := 470.0
const COLONY_INSPECT_FOOT := 110.0
## How often the shell looks for colonists in the running world (the populations snapshot).
const COLONY_CHECK_S := 2.0
const THEME := preload("res://ui/theme.tres")
const SETTINGS := "user://shell.cfg"
## The Fine models checkbox before a viewer has ticked or cleared it (FINE-ON).
const FINE_DEFAULT := true
const THUMB := Vector2i(320, 160)
## SAVE-BACKDROP: a save's larger picture, behind the loading screen and the title's Continue
## (save_files.gd `BACKDROP`): at most this many pixels across, and its lossy WebP quality
## (0 to 1). shell.cfg's `[saves] backdrop_width` and `backdrop_quality` set them.
const BACKDROP_WIDTH := 1280
const BACKDROP_QUALITY := 0.8
## UI-LOAD: how long the loading screen waits, after the world is installed, for its first
## frame before it gives up and shows whatever the view has (a renderer that draws nothing).
## A cold render core warms up in 45–75 s on a new build or world shape (render thread,
## 10-25), so the cap sits well past that.
const LOADING_DRAW_WAIT_S := 180.0
## UI-LOAD: past this wait for the first frame, the screen adds that the view is still being
## prepared, so a cold warm-up doesn't look stuck.
const LOADING_NOTE_S := 20.0
## SCREENSAVER: the cursor hides after the mouse has rested this long over the world.
const CURSOR_REST_S := 3.0

## Set before the node enters the tree (tests, pictures), or from the command line.
var saves_root := ""
## UI-LOAD: LOADING_DRAW_WAIT_S, shortened by a test of the give-up path.
var loading_draw_wait_s := LOADING_DRAW_WAIT_S
var autoload := true
var start_new := false
var launch_antialiasing := ""
var launch_render_scale := 0
var launch_vine_fine: Variant = null
var launch_sun_shadows := ""
var launch_hdr_output: Variant = null
var screensaver := false
## The screensaver's save: "" for the one Continue opens, a slot name, or a save folder's path.
var screensaver_save := ""
var _mouse_moved_ms := 0
## Where the shell keeps its own small settings (last slot, founding times, the Settings
## tab's choices).
var settings_path := SETTINGS
## What Quit does; tests swap it for a recorder.
var quit_hook: Callable
## QUIT-COMPILE: ends the process at once, with no unload (tests replace it).
var hard_quit_hook: Callable

var session
var world_view: Node
var saves
var settings := ConfigFile.new()
var species := {}  # lineage code name -> label

var ui: Control
var menu
## SUMMON-AGES: the summon page (the party's ages), in place of the menu while it is up.
var summon_page
var slots
var picker
var map_editor
var editor_mode := false
var metrics
## The metrics panel was opened from the pause menu, which it goes back to.
var metrics_from_menu := false
## The tabbed page, and its Field guide and Settings tabs' contents.
var tabbed
var guide
var settings_page
## DEV-PANEL: the dev panel (apostrophe): live render settings in a strip on one edge.
var dev_panel
## The tabbed page was opened from the pause menu, which it goes back to.
var tabbed_from_menu := false
var inspect
var dialog
var notices
var standard_notices := Control.new()
var tooltip: PanelContainer
var tooltip_label: Label
var busy_panel: PanelContainer
var busy_label: Label
## UI-LOAD: the loading screen over the whole shell while a world loads, and what it waits
## for: `name`, `from` (the screen the load was asked from, hidden under it and shown again
## if the load fails: "menu", "slots" or ""), `frame` (the view's frame generation when the
## load began: a different one is the new world drawn) and `installed_ms` (when the world
## was installed; -1 before).
var loading: Control
var boot := preload("res://ui/boot_screen.gd").new()
var waking = preload("res://ui/waking.tscn").instantiate()
var _restore_fixed_camera := false
var _restore_dev_panel := false
var _player_picker := false
var _loading := {}
## LOAD-PROGRESS: the loading screen's bar, by the load's weighted parts (ui/load_bar.gd).
var load_bar = LoadBar.new()
var paused_label: Control
## TOP-BAR: the top bar (ui/top_bar.gd): the day, the time and the speed buttons, on screen
## whenever a world is shown and nothing full-screen covers it (`_sync_top_bar`).
var top_bar
var standard_hud := Control.new()
var drone_screen := preload("res://ui/drone_screen.gd").new()
## The colony HUD, and colony mode: forced by the dev toggle (null: follow the colonists),
## whether colonists were seen, and the free camera's state before colony mode turned it on.
var colony
var colony_forced = null
var colony_seen := false
var _colony_check := COLONY_CHECK_S
## SUMMON-READY: the readiness read and the summon edit in flight (tickets; -1 none).
var _ready_ticket := -1
var _summon_ticket := -1
## SUMMON-AGES: the last summon edit sent ({} none yet), for the tests.
var summon_sent := {}
var _free_before := false

## The player paused the world (Select or P) outside any menu.
var player_paused := false
var pending_save := {}
var pending_load := ""
## CAM-POSE: the load under way opens at its save's camera pose (the renderer took it).
var _load_pose := false
var pending_autosave := ""
var queued_load := ""
var pending_thumbnail := {}
## A thumbnail for `pending_thumbnail` is being read back from the GPU (APP-SAVE-STALL): the
## number of that reading and the frame it was asked on. One not back within THUMB_WAIT_FRAMES
## is given up, and does nothing if it comes later (REVIEW-APP-FIX).
var _thumbnail_reading := false
var _thumbnail_read := 0
var _thumbnail_read_frame := 0
## The thumbnail write for the autosave in flight on the save files' thread (its job id; 0 none).
var _thumbnail_job := 0
## Numbers the manual saves, so a thumbnail arriving late finds its own (APP-SAVE-STALL).
var _save_serial := 0
var thumbnail_handoff := {}
var quit_after_save := false
var quit_save_done := false
## `quit_hook` has been called: no thumbnail work starts or lands after it (REVIEW-APP-FIX).
var quit_called := false
## The view's frame generation when the picked world's founding began (UI-LOAD).
var _found_frame = null
var _hovered := -1
## COLONY-WINDOW: the animal the last world click picked (−1 none), read by `_on_cell_clicked`.
var _click_animal := -1


func _ready() -> void:
	_read_args()
	if screensaver and DisplayServer.get_name() != "headless":
		get_window().mode = Window.MODE_FULLSCREEN
	WindowFit.fit_window(get_window())
	_actions()
	get_tree().auto_accept_quit = false
	if not quit_hook.is_valid():
		quit_hook = _leave
	if not hard_quit_hook.is_valid():
		hard_quit_hook = func(): OS.kill(OS.get_process_id())
	settings.load(settings_path)
	# DOT-FONT: the dot font the viewer chose in the dev panel (Gridlite unless they chose ours).
	DotFont.use(str(settings.get_value("view", "dot_font", "gridlite")))
	_upgrade_sampling()
	session = CubariumSession.new()
	var table = session.query("species", null)
	if table is Dictionary:
		for a in table.get("animals", []):
			species[a["name"]] = a["label"]
	if screensaver:
		_screensaver_root()
	if saves_root == "":
		saves_root = ProjectSettings.globalize_path("user://saves")
	saves = Saves.new(saves_root)

	world_view = WorldViews.make()
	add_child(world_view)
	if world_view is Control:
		(world_view as Control).set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	world_view.attach(session)
	world_view.animal_hovered.connect(_on_hovered)
	world_view.animal_clicked.connect(_on_clicked)
	if world_view.has_signal("cell_clicked"):
		world_view.cell_clicked.connect(_on_cell_clicked)
	_apply_stored_motion()
	_build_ui()
	if world_view.has_method("set_scope_enabled"):
		world_view.set_scope_enabled(settings.get_value("view", "zoom_scope", true))
	world_view.set_fine_enabled(current_fine_enabled())
	if launch_antialiasing != "":
		world_view.set_antialiasing(launch_antialiasing)
	elif settings.has_section_key("view", "antialiasing"):
		world_view.set_antialiasing(settings.get_value("view", "antialiasing"))
	if launch_render_scale != 0:
		world_view.set_render_scale(launch_render_scale)
	elif settings.has_section_key("view", "render_scale"):
		world_view.set_render_scale(settings.get_value("view", "render_scale"))
	if launch_vine_fine != null:
		world_view.set_vine_fine(bool(launch_vine_fine))
	elif settings.has_section_key("view", "vine_fine"):
		world_view.set_vine_fine(settings.get_value("view", "vine_fine"))
	if launch_sun_shadows != "":
		world_view.set_sun_shadows(launch_sun_shadows)
	elif settings.has_section_key("view", "sun_shadows"):
		world_view.set_sun_shadows(settings.get_value("view", "sun_shadows"))
	if settings.has_section_key("view", "fine_detail"):
		world_view.set_fine_detail(settings.get_value("view", "fine_detail", "normal"))
	if settings.has_section_key("view", "fine_animal_draw"):
		world_view.set_fine_animal_draw(settings.get_value("view", "fine_animal_draw", "skin"))
	# CAM: the free camera is a live world's camera unless the viewer chose Fixed Camera.
	if world_view.has_method("set_camera_locked"):
		world_view.set_camera_locked(current_fixed_camera())
	# FX-SETTING: the Settings tab's particle level, once a viewer has picked one, over the
	# config's [particles]; never picked, the config's stand.
	if settings.has_section_key("view", "particles") and world_view.has_method("set_particle_level"):
		world_view.set_particle_level(settings.get_value("view", "particles", "off"))
	# RTX-APP: the free camera's sun traced in hardware where the GPU can (no Settings control
	# yet: `ray_queries = false` under [view] in the settings file keeps it marched).
	if world_view.has_method("set_ray_queries"):
		world_view.set_ray_queries(settings.get_value("view", "ray_queries", true))
	# FRAME-HANDOFF: frames handed to the view on the GPU where it can run (no Settings control
	# yet: `frame_handoff = false` under [view] in the settings file keeps them on the CPU path).
	if world_view.has_method("set_frame_handoff"):
		world_view.set_frame_handoff(settings.get_value("view", "frame_handoff", true))
	# HDR-OUTPUT: off by default (`hdr_output = true` under [view] or `--hdr` turns it on).
	if world_view.has_method("set_hdr_output"):
		var hdr_on := bool(launch_hdr_output) if launch_hdr_output != null else bool(settings.get_value("view", "hdr_output", false))
		var hdr_pw := float(settings.get_value("view", "hdr_paper_white_nits", 200.0))
		var hdr_peak := float(settings.get_value("view", "hdr_peak_nits", 1000.0))
		if hdr_on or launch_hdr_output != null or settings.has_section_key("view", "hdr_output"):
			world_view.set_hdr_output(hdr_on, hdr_pw, hdr_peak)

	open_menu()
	if start_new:
		open_picker()
	elif screensaver:
		_start_screensaver.call_deferred()


func _read_args() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size():
		match args[i]:
			"--saves":
				if i + 1 < args.size():
					saves_root = args[i + 1]
			"--antialiasing":
				if i + 1 < args.size() and args[i + 1] in ["off", "smooth", "four_samples"]:
					launch_antialiasing = args[i + 1]
				else:
					push_error("--antialiasing takes off, smooth or four_samples")
			"--render-scale":
				if i + 1 < args.size() and args[i + 1] in ["100", "67", "50"]:
					launch_render_scale = args[i + 1].to_int()
				else:
					push_error("--render-scale takes 100, 67 or 50")
			"--vine-fine":
				if i + 1 < args.size() and args[i + 1] in ["on", "off"]:
					launch_vine_fine = args[i + 1] == "on"
				else:
					push_error("--vine-fine takes on or off")
			"--sun-shadows":
				if i + 1 < args.size() and args[i + 1] in ["map", "traced"]:
					launch_sun_shadows = args[i + 1]
				else:
					push_error("--sun-shadows takes map or traced")
			"--hdr":
				launch_hdr_output = true
			"--no-hdr":
				launch_hdr_output = false
			"--no-autoload":
				autoload = false
			"--new":
				start_new = true
			"--screensaver":
				screensaver = true
				if i + 1 < args.size() and not args[i + 1].begins_with("--"):
					screensaver_save = args[i + 1]


## A screensaver save given as a path (it holds a "/"): its parent folder becomes the saves
## root and its own name the slot. A relative path is the launching shell's (Godot's
## `--path` moves the working directory into game/, but leaves `PWD`).
func _screensaver_root() -> void:
	if "/" not in screensaver_save:
		return
	var path := screensaver_save.rstrip("/")
	if not path.is_absolute_path():
		var from := OS.get_environment("PWD")
		path = (from if from != "" else ProjectSettings.globalize_path("res://")).path_join(path)
	path = path.simplify_path()
	saves_root = path.get_base_dir()
	screensaver_save = path.get_file()


## SCREENSAVER: open the screensaver's save the way Continue does (the loading screen, then
## the world running with every screen closed); a failed load comes back to the title menu.
func _start_screensaver() -> void:
	var slot := screensaver_save if screensaver_save != "" else _last_slot()
	if slot == "":
		notices.add("Screensaver: there is no save to resume. Start a new world first.", true)
		return
	load_slot(slot)


## The shell's input actions, made here so the project file stays package A's.
func _actions() -> void:
	var key := func(k: Key) -> InputEvent:
		var e := InputEventKey.new()
		e.physical_keycode = k
		return e
	var pad := func(b: JoyButton) -> InputEvent:
		var e := InputEventJoypadButton.new()
		e.button_index = b
		return e
	for a in [["shell_menu", [key.call(KEY_ESCAPE), pad.call(JOY_BUTTON_START)]],
			["shell_back", [pad.call(JOY_BUTTON_B)]],
			["shell_pause", [key.call(KEY_P), pad.call(JOY_BUTTON_BACK)]],
			["shell_metrics", [key.call(KEY_BACKSLASH)]],
			["shell_guide", [key.call(KEY_G), pad.call(JOY_BUTTON_Y)]],
			["shell_tab_prev", [key.call(KEY_Q), pad.call(JOY_BUTTON_LEFT_SHOULDER)]],
			["shell_tab_next", [key.call(KEY_E), pad.call(JOY_BUTTON_RIGHT_SHOULDER)]],
			# DEV-PANEL: the dev panel. The apostrophe: on the main block, and bound to nothing
			# else (the backquote is the colony's dev menu, Shift + backquote dev colony mode).
			["shell_dev_panel", [key.call(KEY_APOSTROPHE)]],
			# CAM-FOLLOW: F follows the animal in the open inspect panel, as its Follow button does.
			["shell_follow", [key.call(KEY_F)]]]:
		if InputMap.has_action(a[0]):
			continue
		InputMap.add_action(a[0])
		for e in a[1]:
			InputMap.action_add_event(a[0], e)
	# No F keys (Wrysk 2026-11-26, design/ui/design-language.md, "Layout notes"): drop Godot's own F-key
	# defaults too (ui_filedialog_refresh's F5), so nothing in the app answers to F1–F12.
	var f_key := RegEx.create_from_string("^F([1-9]|1[0-2])$")
	for action in InputMap.get_actions():
		for e in InputMap.action_get_events(action):
			if e is InputEventKey and (f_key.search(OS.get_keycode_string(e.keycode)) != null
					or f_key.search(OS.get_keycode_string(e.physical_keycode)) != null):
				InputMap.action_erase_event(action, e)


func _build_ui() -> void:
	var layer := CanvasLayer.new()
	layer.layer = 10
	add_child(layer)
	ui = Control.new()
	ui.theme = THEME
	ui.set_anchors_and_offsets_preset(Control.PRESET_TOP_LEFT)
	ui.mouse_filter = Control.MOUSE_FILTER_IGNORE
	layer.add_child(ui)

	# The neon screens (ui/*.tscn) carry ui/neon/neon_theme.tres themselves; the picker,
	# Settings and the dev metrics keep the dev theme above.
	standard_hud.name = "StandardHUD"
	standard_hud.mouse_filter = Control.MOUSE_FILTER_IGNORE
	ui.add_child(standard_hud)
	standard_hud.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	paused_label = PausedBadge.instantiate()
	paused_label.visible = false
	standard_hud.add_child(paused_label)

	# Under every panel and screen: the colony HUD (off until colony mode).
	colony = ColonyHudScene.instantiate()
	standard_hud.add_child(colony)
	colony.setup(session, world_view)

	# TOP-BAR: over the HUD (whose rail sits under it), under every panel and screen.
	top_bar = TopBarScene.instantiate()
	top_bar.visible = false
	standard_hud.add_child(top_bar)
	top_bar.setup(session, self)
	colony.set_top_bar(top_bar)

	inspect = InspectPanel.instantiate()
	inspect.shell = self
	inspect.closed.connect(_on_inspect_closed)
	standard_hud.add_child(inspect)
	colony.avoid(inspect)
	drone_screen.shell = self
	ui.add_child(waking)
	ui.add_child(drone_screen)
	if world_view.has_signal("drone_changed"):
		world_view.drone_changed.connect(_on_drone_changed)

	busy_panel = BusyPanel.instantiate()
	busy_panel.visible = false
	busy_label = busy_panel.get_node("Margin/Text")
	ui.add_child(busy_panel)

	menu = PauseMenu.instantiate()
	menu.shell = self
	menu.chosen.connect(_on_menu.bind(true))
	ui.add_child(menu)

	summon_page = SummonPage.instantiate()
	summon_page.shell = self
	summon_page.summon.connect(summon_colonists)
	summon_page.back.connect(close_summon_page)
	ui.add_child(summon_page)

	slots = SaveSlots.instantiate()
	slots.shell = self
	slots.back.connect(func(): close_screen(slots))
	ui.add_child(slots)

	picker = NewWorld.instantiate()
	picker.shell = self
	picker.founding_started.connect(_picker_founding_started)
	picker.founding_failed.connect(_picker_founding_failed)
	picker.founding_progress.connect(func(value):
		if boot.visible:
			boot.progress("FOUNDING WORLD", value))
	picker.back.connect(func(): close_screen(picker))
	ui.add_child(picker)
	picker.setup()

	map_editor = MapEditor.instantiate()
	map_editor.shell = self
	map_editor.back.connect(leave_map_editor)
	ui.add_child(map_editor)
	map_editor.setup(session, world_view)

	metrics = MetricsPanel.new()
	metrics.shell = self
	metrics.back.connect(close_metrics)
	ui.add_child(metrics)

	tabbed = TabbedPage.instantiate()
	tabbed.shell = self
	ui.add_child(tabbed)
	guide = tabbed.guide
	guide.show_in_world.connect(_on_show_in_world)
	# MENU-TABS: the Colonists tab's Follow, and the HUD rail's shortcut onto that tab.
	tabbed.colonists.follow.connect(_on_follow_colonist)
	colony.colonists_page_requested.connect(open_colonists_page)
	settings_page = tabbed.settings
	settings_page.changed.connect(_on_motion_changed)
	settings_page.scope_changed.connect(_on_scope_changed)
	settings_page.particles_changed.connect(_on_particles_changed)
	settings_page.fine_changed.connect(_on_fine_changed)
	settings_page.fine_detail_changed.connect(_on_fine_detail_changed)
	settings_page.antialiasing_changed.connect(_on_antialiasing_changed)
	settings_page.render_scale_changed.connect(_on_render_scale_changed)
	settings_page.vine_fine_changed.connect(_on_vine_fine_changed)
	settings_page.sun_shadows_changed.connect(_on_sun_shadows_changed)
	settings_page.fine_draw_changed.connect(_on_fine_draw_changed)
	settings_page.fixed_camera_changed.connect(_on_fixed_camera_changed)

	# DEV-PANEL: over the screens (the Settings tab included), under the dialog and the
	# loading screen. Not an overlay: the world runs and takes input round it.
	dev_panel = DevPanel.new()
	dev_panel.shell = self
	ui.add_child(dev_panel)

	dialog = Dialog.instantiate()
	dialog.shell = self
	ui.add_child(dialog)

	# Over every screen and dialog, under the tooltip and the notices (a failed load's
	# reason shows over it as it clears).
	loading = LoadingScreen.instantiate()
	loading.shell = self
	ui.add_child(loading)

	# On top of everything: the hover tooltip and the notices.
	tooltip = PanelContainer.new()
	tooltip.theme_type_variation = &"Tip"
	tooltip.mouse_filter = Control.MOUSE_FILTER_IGNORE
	tooltip.visible = false
	tooltip_label = Label.new()
	tooltip.add_child(tooltip_label)
	ui.add_child(tooltip)

	notices = Notices.instantiate()
	notices.shell = self
	standard_notices.mouse_filter = Control.MOUSE_FILTER_IGNORE
	ui.add_child(standard_notices)
	standard_notices.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	standard_notices.add_child(notices)
	ui.add_child(boot)
	boot.stream_seen.connect(_remember_boot)
	boot.confirmed.connect(_boot_confirmed)
	boot.finished.connect(_start_waking)
	waking.finished.connect(_hand_over_drone)
	get_viewport().size_changed.connect(_fit_ui)
	_fit_ui()


func _fit_ui() -> void:
	WindowFit.apply(ui, get_viewport().get_visible_rect().size)
	WindowFit.fit_inspector(inspect, ui)
	_place_inspect()


## The animal panel: in colony mode a bracket frame under the HUD's tools, 440 wide, short of
## the notices at the bottom (round 5 option F); elsewhere its own place on the right.
func _place_inspect() -> void:
	var framed: bool = colony != null and colony.active
	if framed != bool(inspect.get_meta("framed", false)):
		inspect.set_framed(framed)
		inspect.set_meta("framed", framed)
		if not framed:
			inspect.anchor_left = 1.0
			inspect.anchor_right = 1.0
			inspect.offset_left = -560.0
			inspect.offset_right = -40.0
			WindowFit.fit_inspector(inspect, ui)
	# The notices keep the HUD's 24 px margin in colony mode (round 5 option F), 40 elsewhere.
	var margin := COLONY_EDGE if framed else 40.0
	notices.offset_left = margin
	notices.offset_right = margin + 720.0
	notices.offset_top = -margin
	notices.offset_bottom = -margin
	if not framed:
		# TOP-BAR: on the right, under the top bar when it shows (its authored top otherwise).
		var top := maxf(0.0, (ui.size.y - WindowFit.DESIGN_SIZE.y) * 0.5) + 40.0
		if top_bar != null and top_bar.visible:
			top = maxf(top, top_bar.offset_top + top_bar.size.y + COLONY_EDGE)
		if inspect.offset_top != top:
			inspect.offset_top = top
			inspect.offset_bottom = minf(top + 1000.0, ui.size.y - 40.0)
		return
	# Each frame: an anchor set redraws the panel even unchanged (offsets don't), so only on change.
	if inspect.anchor_left != 0.0 or inspect.anchor_right != 0.0 or inspect.anchor_top != 0.0 or inspect.anchor_bottom != 0.0:
		inspect.anchor_left = 0.0
		inspect.anchor_right = 0.0
		inspect.anchor_top = 0.0
		inspect.anchor_bottom = 0.0
	inspect.offset_left = COLONY_INSPECT_LEFT
	inspect.offset_right = COLONY_INSPECT_LEFT + COLONY_INSPECT_W
	inspect.offset_top = colony.inspect_top()
	inspect.offset_bottom = maxf(inspect.offset_top + 200.0, ui.size.y - COLONY_INSPECT_FOOT)


# --- State --------------------------------------------------------------------------

func has_world() -> bool:
	return not editor_mode and session.status().get("running", false)


## "saving", "loading" or "".
func busy() -> String:
	if pending_autosave != "":
		return "saving"
	if not pending_save.is_empty():
		return "saving"
	if pending_load != "":
		return "loading"
	var status: Dictionary = session.status()
	if status.get("saving", false):
		return "saving"
	return ""


## Whether anything covers the world: the menu, a screen, a dialog or the loading screen.
func overlay_open() -> bool:
	return menu.visible or summon_page.visible or slots.visible or picker.visible or tabbed.visible or metrics.visible or dialog.is_open() \
		or loading.visible or boot.visible or waking.visible


func species_label(name: String) -> String:
	return species.get(name, name)


func _last_slot() -> String:
	return str(_continue_save().get("name", ""))


## Continue on the main screen: the save its card shows. One gone since the card was filled
## is not loaded: the card is filled again and nothing loads by surprise.
func _continue_shown() -> void:
	var shown := str(menu.main_screen.save.get("name", ""))
	if shown != "" and saves.exists(shown):
		load_slot(shown)
	else:
		menu.open(false, _continue_save())


## The save Continue opens, as the saves list gives it (name, meta, thumb); {} for none.
func _continue_save() -> Dictionary:
	var slots_now: Array = saves.list(session)
	var named: String = settings.get_value("shell", "last_slot", "")
	var home: String = saves.home_of(named) if named != "" else ""
	# Continue resumes the attached autosave even when a newer manual snapshot exists.
	for s in slots_now:
		if s["name"] == home and s.get("loadable", false):
			return s
	for s in slots_now:
		if saves.is_autosave(s["name"]) and s.get("loadable", false):
			return s
	for s in slots_now:
		if s.get("loadable", false):
			return s
	return {}


func founding_estimate_s(key: String) -> float:
	return settings.get_value("founding_s", key, 0.0)


func record_founding_s(key: String, seconds: float) -> void:
	settings.set_value("founding_s", key, seconds)
	settings.save(settings_path)


## LOAD-PROGRESS: the seconds each part of a load took the last time a world of size `key`
## ("WxHxD") loaded here: shell.cfg's `[load_s]`, one Dictionary per size ({save, read,
## rebuild, view}); {} when none has.
func load_estimate_s(key: String) -> Dictionary:
	if key == "":
		return {}
	var d = settings.get_value("load_s", key, {})
	return d if d is Dictionary else {}


## Keep the parts `seconds` measured (others keep their last time).
func record_load_s(key: String, seconds: Dictionary) -> void:
	if key == "" or seconds.is_empty():
		return
	var d := load_estimate_s(key).duplicate()
	for p in seconds:
		d[p] = snappedf(float(seconds[p]), 0.001)
	settings.set_value("load_s", key, d)
	settings.save(settings_path)


func _remember_slot(name: String) -> void:
	settings.set_value("shell", "last_slot", name)
	settings.save(settings_path)


# --- Input --------------------------------------------------------------------------

func _input(event: InputEvent) -> void:
	if event is InputEventMouseMotion:
		_mouse_moved_ms = Time.get_ticks_msec()
	# UI-LOAD: the loading screen takes every input; nothing behind it hears a key, a button
	# or the mouse.
	if waking.visible:
		get_viewport().set_input_as_handled()
		if event is InputEventKey and event.pressed and not event.echo and event.keycode == KEY_ESCAPE \
				and settings.get_value("shell", "waking_seen", false):
			waking.finish()
		return
	if boot.visible:
		if boot.takes(event):
			get_viewport().set_input_as_handled()
		return
	if loading.visible:
		get_viewport().set_input_as_handled()
		return
	if event.is_echo():
		return
	# DEV-PANEL: the dev panel opens and closes over anything, the map editor included.
	if event.is_action_pressed("shell_dev_panel") and not _typing():
		get_viewport().set_input_as_handled()
		dev_panel.toggle()
		return
	# The editor owns its mode. Living-world shortcuts and pause controls stay in gameplay.
	if editor_mode and not dialog.is_open():
		if event is InputEventKey and _typing():
			return
		if event.is_action_pressed("shell_menu") or event.is_action_pressed("shell_back"):
			get_viewport().set_input_as_handled()
			leave_map_editor()
		return
	if event.is_action_pressed("shell_menu"):
		get_viewport().set_input_as_handled()
		escape(event is InputEventJoypadButton)
	elif event.is_action_pressed("shell_back"):
		if back_one():
			get_viewport().set_input_as_handled()
	elif event.is_action_pressed("shell_metrics") and not _typing():
		get_viewport().set_input_as_handled()
		if metrics.visible:
			close_metrics()
		elif has_world() and not dialog.is_open() and not summon_page.visible and not slots.visible and not picker.visible and not tabbed.visible:
			open_metrics()
	elif event.is_action_pressed("shell_guide") and not _typing():
		if guide.visible:
			# Inside the guide the pad's Y is Show in world; G closes it.
			get_viewport().set_input_as_handled()
			if event is InputEventJoypadButton:
				guide.press_show()
			else:
				close_tabbed()
		elif tabbed.visible:
			# On another tab, G or Y goes to the Field guide tab.
			get_viewport().set_input_as_handled()
			if not dialog.is_open():
				tabbed.show_tab("guide")
		elif has_world() and not dialog.is_open() and not summon_page.visible and not slots.visible and not picker.visible and not metrics.visible:
			get_viewport().set_input_as_handled()
			open_guide()
	elif (event.is_action_pressed("shell_tab_prev") or event.is_action_pressed("shell_tab_next")) and tabbed.visible:
		# Q and E typed into the search box stay text; LB and RB switch tabs from anywhere.
		if not dialog.is_open() and not (_typing() and event is InputEventKey):
			get_viewport().set_input_as_handled()
			tabbed.step(-1 if event.is_action_pressed("shell_tab_prev") else 1)
	elif event.is_action_pressed("shell_follow") and inspect.is_visible_in_tree() and not inspect.dead \
			and not overlay_open() and not dialog.is_open() and not _typing():
		get_viewport().set_input_as_handled()
		toggle_follow()
	elif event.is_action_pressed("shell_pause") and not overlay_open() and not _typing():
		get_viewport().set_input_as_handled()
		set_player_paused(not player_paused)
	elif event is InputEventKey and event.pressed and ColonyBindings.is_key("dev_colony_mode", event) \
			and has_world() and not overlay_open() and not _typing():
		get_viewport().set_input_as_handled()
		colony_forced = not colony_mode()
		_sync_colony_mode()


func _typing() -> bool:
	var focus := get_viewport().gui_get_focus_owner()
	return focus is LineEdit or focus is TextEdit


## Esc (or Start): close the innermost thing open; with nothing open, toggle the menu.
## Start skips the inspect panel and goes straight to the menu.
func escape(start := false) -> void:
	if back_one(start):
		return
	if menu.visible:
		close_menu()
	else:
		open_menu()


## Close the innermost dialog, screen or panel; false when only the menu (or nothing)
## is open. Closing the menu itself counts, when a world can resume.
func back_one(start := false) -> bool:
	if dialog.is_open():
		dialog.cancel()
		return true
	if editor_mode:
		leave_map_editor()
		return true
	if drone_screen.visible and drone_screen.selected >= 0 and not start:
		drone_screen.pick(-1)
		return true
	if standard_hud.visible and not overlay_open() and colony.escape():
		return true
	if summon_page.visible:
		close_summon_page()
		return true
	if picker.visible:
		if not picker.back_one():
			close_screen(picker)
		return true
	if slots.visible:
		close_screen(slots)
		return true
	if metrics.visible:
		close_metrics()
		return true
	if tabbed.visible:
		close_tabbed()
		return true
	if inspect.is_visible_in_tree() and not menu.visible and not start:
		inspect.close()
		return true
	if menu.visible and not start and has_world():
		close_menu()
		return true
	return false


func set_player_paused(on: bool) -> void:
	player_paused = on
	if on:
		session.pause()
	else:
		session.resume()


# --- Menu and screens ---------------------------------------------------------------

func open_menu() -> void:
	session.pause()
	menu.open(has_world(), _continue_save() if not has_world() else {})
	_ask_readiness()
	world_view.set("input_enabled", false)
	_hover_off()


func close_menu() -> void:
	if not has_world():
		menu.focus_first()
		return
	menu.visible = false
	if not player_paused:
		session.resume()


func _on_menu(item: String, player_choice := false) -> void:
	match item:
		"summon":
			open_summon_page()
		"resume":
			if has_world():
				close_menu()
			else:
				_continue_shown()
		"save":
			slots.open("save")
		"load":
			slots.open("load")
		"new":
			open_picker(player_choice)
		"map":
			open_map_editor()
		"settings":
			open_settings()
		"metrics":
			open_metrics()
		"guide":
			open_guide()
		"quit":
			request_quit()


func open_picker(player_choice := false) -> void:
	_player_picker = player_choice
	if has_world() and busy() == "":
		_request_autosave("switch")
	picker.open()


func open_map_editor() -> void:
	if has_world() or busy() != "":
		return
	close_all()
	editor_mode = true
	player_paused = false
	map_editor.open()


## Leave the editor for the title (Back to title, Esc, the pad's Start or B). With unsaved map
## work it asks first, as Quit does (Wrysk 2026-11-30, design/ui/design-language.md, "Layout notes": "Map Editor
## unsaved-changes prompt"); Cancel stays in the editor with everything as it was.
func leave_map_editor() -> void:
	if map_editor.ask_unsaved("Leave without saving?", "Leave without saving", close_map_editor):
		return
	close_map_editor()


func close_map_editor() -> void:
	map_editor.leave()
	session.close()
	world_view.detach()
	world_view.attach(session)
	if world_view.has_method("set_free_camera"):
		world_view.set_free_camera(false)
	editor_mode = false
	open_menu()


## Back from a screen to the menu under it. Leaving the picker cancels what it was
## drawing or founding.
func close_screen(screen: Control) -> void:
	if screen == picker:
		picker.leave()
	screen.visible = false
	# Back on the main screen it is opened again: a save renamed, deleted or made meanwhile
	# changes what Continue opens.
	if not menu.visible or not has_world():
		open_menu()
	else:
		menu.focus_first()


## VRAM-FIT: what the player reads while the world is drawn smaller, or not at all, for want
## of video memory (the world view's `video_memory_state()`); held in the notices until full
## quality is back. No numbers: what is happening, in plain words.
const VIDEO_MEMORY_NOTICES := [
	"",
	"Video memory is short: drawing at lower quality.",
	"Video memory is short: drawing at a lower resolution.",
	"Can't draw the world: video memory is full. Retrying…",
]
var _video_memory := 0


func _show_video_memory() -> void:
	if notices == null:
		return
	var state := 0
	if world_view != null and is_instance_valid(world_view) and world_view.has_method("video_memory_state"):
		state = int(world_view.video_memory_state())
	if state == _video_memory:
		return
	_video_memory = state
	var text := video_memory_notice(state)
	if text == "":
		notices.release("video memory")
	else:
		notices.hold("video memory", text, video_memory_warns(state))


## The notice for video-memory state `state` ("" for none: full quality).
static func video_memory_notice(state: int) -> String:
	return VIDEO_MEMORY_NOTICES[state] if state > 0 and state < VIDEO_MEMORY_NOTICES.size() else ""


## Whether it is shown as a warning (nothing drawn); a smaller picture is a plain notice.
static func video_memory_warns(state: int) -> bool:
	return state == VIDEO_MEMORY_NOTICES.size() - 1


## LOAD-FAIL: what the player reads when the world's graphics (the renderer's shader
## pipelines) could not be prepared, or are slow to be: on the loading screen's line while it
## is up, else held in the notices until the world is drawn. Plain words, the renderer's
## reason in one line, and where the log is. A slow build is said from GRAPHICS_SLOW_S on.
const GRAPHICS_SLOW_S := 10.0
var _graphics_said := ""


## The world view renderer's `graphics_state()` ({state, waited_s, reason}), or {} from a
## renderer without it.
func _graphics_state() -> Dictionary:
	var r = world_view.get("renderer") if world_view != null else null
	if r == null or not (r is Object) or not r.has_method("graphics_state"):
		return {}
	var g = r.graphics_state()
	return g if g is Dictionary else {}


## What to say of graphics state `g`, "" for nothing. `log_path`: where the log file is.
static func graphics_text(g: Dictionary, log_path: String) -> String:
	match str(g.get("state", "")):
		"failed":
			var why := str(g.get("reason", "")).strip_edges()
			return "The graphics could not be prepared, so the world can't be shown.\nThe renderer said: %s\nThe log is at %s" \
				% [why if why != "" else "no reason given", log_path]
		"building":
			var waited := float(g.get("waited_s", 0.0))
			if waited >= GRAPHICS_SLOW_S:
				return "Still preparing the graphics… (%d s so far)" % int(waited)
	return ""


## Whether state `g` is shown as a warning (a failure); a slow build is a plain notice.
static func graphics_warns(g: Dictionary) -> bool:
	return str(g.get("state", "")) == "failed"


## The app's log file, as a full path.
static func log_file_path() -> String:
	var path := str(ProjectSettings.get_setting("debug/file_logging/log_path", "user://logs/godot.log"))
	return ProjectSettings.globalize_path(path)


## Once the loading screen is gone: the graphics' state held in the notices (or released).
func _show_graphics() -> void:
	if notices == null or loading == null:
		return
	var g := _graphics_state() if not loading.visible else {}
	var text := graphics_text(g, log_file_path())
	if text == _graphics_said:
		return
	_graphics_said = text
	if text == "":
		notices.release("graphics")
	else:
		notices.hold("graphics", text, graphics_warns(g))


func close_all() -> void:
	dialog.cancel()
	picker.leave()
	picker.visible = false
	summon_page.visible = false
	slots.visible = false
	metrics.visible = false
	tabbed.close()
	menu.visible = false
	map_editor.visible = false


func _process(delta: float) -> void:
	for n in session.take_notices():
		_on_notice(n)
	_show_video_memory()
	_show_graphics()
	for n in session.take_save_notices():
		_on_autosave_notice(n)
	for r in saves.files.take():
		_on_file_done(r)
	_save_thumbnail_overdue()
	_refresh_autosave_thumbnail()
	if quit_after_save and busy() == "":
		if quit_save_done or not has_world():
			quit_after_save = false
			quit_called = true
			quit_hook.call()
		else:
			_request_autosave("quit")
	world_view.set("input_enabled", not overlay_open() and busy() != "loading" and not _typing())
	_sync_top_bar()
	_sync_drone_visibility()
	# TOP-BAR: Paused is the top bar's wherever it shows; the badge only where it does not.
	paused_label.visible = player_paused and not overlay_open() and not top_bar.visible
	_place_inspect()
	# UI-LOAD: a load shows the loading screen instead (the busy panel sat under the title
	# menu, so Continue showed nothing).
	busy_panel.visible = pending_autosave in ["initial", "attach", "quit"] and not slots.visible and not loading.visible and not boot.visible and not waking.visible
	_follow_loading()
	_sync_view_hold()
	if tooltip.visible:
		var at := ui.get_local_mouse_position() + Vector2(18, 18)
		at.x = clampf(at.x, 8.0, maxf(8.0, ui.size.x - tooltip.size.x - 8))
		at.y = clampf(at.y, 8.0, maxf(8.0, ui.size.y - tooltip.size.y - 8))
		tooltip.position = at
	if inspect.visible and inspect.dead:
		world_view.stop_follow()
	inspect.set_following(inspect.visible and inspect.animal_id >= 0 and world_view.following == inspect.animal_id)
	_take_summon_replies()
	_colony_check += delta
	if _colony_check >= COLONY_CHECK_S:
		_colony_check = 0.0
		colony_seen = has_world() and _has_colonists()
		_sync_colony_mode()
	colony.visible = colony.active and not overlay_open()
	if screensaver:
		_rest_cursor()


## SCREENSAVER: hide the cursor while it rests over the world; any movement or a screen
## shows it. A captured or confined mouse (a camera's) is left alone.
func _rest_cursor() -> void:
	if Input.mouse_mode not in [Input.MOUSE_MODE_VISIBLE, Input.MOUSE_MODE_HIDDEN]:
		return
	var resting := Time.get_ticks_msec() - _mouse_moved_ms >= int(CURSOR_REST_S * 1000.0)
	var want := Input.MOUSE_MODE_HIDDEN if resting and not overlay_open() else Input.MOUSE_MODE_VISIBLE
	if Input.mouse_mode != want:
		Input.mouse_mode = want


# --- The top bar (TOP-BAR) ----------------------------------------------------------

## Shown with a world and nothing full-screen over it; hidden in the colony's plan view, whose
## time line stands in for it. Kept left of the dev panel when that is docked on the right.
func _sync_top_bar() -> void:
	var want: bool = has_world() and (waking.visible or not overlay_open()) and not (colony.active and colony.plan_open())
	if want and not top_bar.visible:
		top_bar.sync()
	top_bar.visible = want
	top_bar.right_inset = DevPanel.WIDTH + DevPanel.EDGE if dev_panel.visible and dev_panel.dock == "right" else 0.0


func _on_drone_changed(on: bool) -> void:
	standard_hud.visible = not on
	if on:
		_hover_off()
		colony.cancel_pointer_gesture()
		if not waking.visible:
			drone_screen.enter()
		if inspect.visible:
			drone_screen.pick(inspect.animal_id)
			world_view.set_highlight(-1)
	else:
		if _restore_fixed_camera:
			_restore_fixed_camera = false
			world_view.set_camera_locked(current_fixed_camera())
		if inspect.visible and not inspect.dead:
			world_view.set_highlight(inspect.animal_id)
	_sync_drone_visibility()


func _sync_drone_visibility() -> void:
	drone_screen.visible = not standard_hud.visible and (waking.visible or not overlay_open())
	standard_notices.visible = not drone_screen.visible


# --- Colony mode --------------------------------------------------------------------

func colony_mode() -> bool:
	if not has_world():
		return false
	return colony_seen if colony_forced == null else bool(colony_forced)


## Whether the running world has living colonists, from the populations snapshot (no wait).
func _has_colonists() -> bool:
	var pops = session.query("populations", null)
	if not (pops is Dictionary):
		return false
	for a in pops.get("animals", []):
		if a is Dictionary and str(a.get("species", "")) == "colonist":
			return int(a.get("alive", 0)) > 0
	return false


func _sync_colony_mode() -> void:
	var on := colony_mode()
	if on == colony.active:
		return
	if on:
		_free_before = bool(world_view.get("free_camera"))
		if world_view.has_method("set_free_camera"):
			world_view.set_free_camera(true)
		world_view.set("tool", colony)
	else:
		world_view.set("tool", null)
		if world_view.has_method("set_free_camera") and not _free_before:
			world_view.set_free_camera(false)
	colony.set_active(on)


# --- Summon colonists (SUMMON-READY) ------------------------------------------------

## Ask the sim whether the running world is ready for colonists, for the menu's Summon
## colonists (shown only while the world has none). The answer comes on a later frame.
func _ask_readiness() -> void:
	if not has_world() or _has_colonists():
		menu.set_summon(false, false, "")
		return
	if _ready_ticket < 0:
		_ready_ticket = session.query_send("readiness", null)


## SUMMON-AGES: the menu's Summon colonists opens the summon page (the party's ages) in place
## of the menu; the world stays paused under it.
func open_summon_page() -> void:
	if not has_world() or _summon_ticket >= 0:
		return
	menu.visible = false
	_hover_off()
	summon_page.open()


## Back from the summon page to the menu, summoning nobody.
func close_summon_page() -> void:
	if _summon_ticket >= 0:
		return
	summon_page.visible = false
	open_menu()


## Summon the landing party where the readiness check judged, at `ages` ("young": young
## adults, "mixed": mixed ages; SUMMON-AGES); colony mode follows once they stand in the
## world. Refused (the sim's words, as a notice) while the world is not ready.
func summon_colonists(ages := "young") -> void:
	if not has_world() or _summon_ticket >= 0:
		return
	summon_sent = {"colony": {"op": "summon", "ages": ages}}
	_summon_ticket = session.edit_send(summon_sent)


func _take_summon_replies() -> void:
	if _ready_ticket >= 0:
		var t = session.take_reply(_ready_ticket)
		if t is Dictionary and str(t.get("state", "")) != "pending":
			_ready_ticket = -1
			var r = t.get("reply")
			if t.get("state") == "ready" and r is Dictionary and not r.has("error") and has_world() and not _has_colonists():
				menu.set_summon(true, bool(r.get("ready", false)), str(r.get("why", "")))
			else:
				menu.set_summon(false, false, "")
	if _summon_ticket >= 0:
		var t = session.take_reply(_summon_ticket)
		if t is Dictionary and str(t.get("state", "")) != "pending":
			_summon_ticket = -1
			var r = t.get("reply")
			if t.get("state") == "ready" and r is Dictionary and bool(r.get("ok", false)):
				menu.set_summon(false, false, "")
				colony_forced = null
				colony_seen = true
				# The next populations check comes a full interval on, after the snapshot shows them.
				_colony_check = 0.0
				_sync_colony_mode()
				# The page (or the menu) goes and the world resumes.
				if summon_page.visible or menu.visible:
					summon_page.visible = false
					close_menu()
			else:
				var why: String = str(r.get("error", "")) if r is Dictionary else ""
				notices.add(why if why != "" else "Couldn't summon colonists.", true)
				if summon_page.visible:
					summon_page.visible = false
					open_menu()
				else:
					_ask_readiness()


# --- Dev metrics --------------------------------------------------------------------

## The dev metrics panel over the world. From the pause menu it stands in for the menu
## (the world stays paused) and goes back to it; from backslash the world keeps running under it.
func open_metrics() -> void:
	metrics_from_menu = menu.visible
	menu.visible = false
	_hover_off()
	metrics.open()


func close_metrics() -> void:
	metrics.visible = false
	if metrics_from_menu:
		open_menu()


# --- The tabbed page: Field guide, Populations, Settings ------------------------------

## The tabbed page over the world on tab `tab`. From the pause menu it stands in for the
## menu and goes back to it; the world runs under it (unless the player paused it with
## Select or P), and the menu pauses it again on the way back. From G or Y the pause state
## doesn't change.
func open_tabbed(tab: String) -> void:
	tabbed_from_menu = menu.visible
	menu.visible = false
	_hover_off()
	if tabbed_from_menu and has_world() and not player_paused:
		session.resume()
	tabbed.open(tab, has_world())


func close_tabbed() -> void:
	tabbed.close()
	if tabbed_from_menu:
		open_menu()


## The field guide: the tabbed page on its Field guide tab.
func open_guide() -> void:
	open_tabbed("guide")


func close_guide() -> void:
	close_tabbed()


## Show in world: close the guide (and the menu under it), pan to one living animal of
## `lineage` (an adult when there is one) and select it as a click does.
func _on_show_in_world(lineage: String) -> void:
	var rows = session.query("animals", null)
	var pick := -1
	if rows is Array:
		for a in rows:
			if a.get("species", "") != lineage:
				continue
			if pick < 0 or str(a.get("stage", "")) == "adult":
				pick = int(a.get("id", -1))
				if str(a.get("stage", "")) == "adult":
					break
	if pick < 0:
		notices.add("No living %s to show." % species_label(lineage), true)
		return
	tabbed.close()
	tabbed_from_menu = false
	_on_clicked(pick, true)


## MENU-TABS: the HUD rail's shortcut: the tabbed page straight onto Colonists with colonist
## `id` picked (-1: none).
func open_colonists_page(id: int) -> void:
	if not has_world() or overlay_open():
		return
	tabbed.colonists.selected = id
	open_tabbed("colonists")


## The Colonists tab's Follow: close the page (and the menu under it) and follow colonist `id`
## in the world, picked as a click picks it.
func _on_follow_colonist(id: int) -> void:
	tabbed.close()
	tabbed_from_menu = false
	_on_clicked(id, true)


# --- Settings -----------------------------------------------------------------------

## The Settings tab's choices: in the shell's settings file, per viewer. A viewer who has
## chosen them has them applied as the renderer starts, after the environment's overrides
## (what `CUBARIUM_ANIMALS` or `CUBARIUM_ANIMAL_SUBPIXEL` names keeps the environment's
## value for this run); a change on the page applies to the running world at once, over
## both. Without a stored choice the config and the environment decide.
func stored_motion() -> Dictionary:
	if not settings.has_section_key("animals", "movement"):
		return {}
	return {"movement": settings.get_value("animals", "movement", "smooth"),
		"subpixel": settings.get_value("animals", "subpixel", true)}


func _apply_stored_motion() -> void:
	var m := stored_motion()
	if not m.is_empty():
		world_view.set_animal_motion(m["movement"], m["subpixel"], true)


## The settings in force: what the renderer draws with once it runs, else the stored ones.
func current_motion() -> Dictionary:
	var live: Dictionary = world_view.animal_motion() if world_view.has_method("animal_motion") else {}
	if live.has("movement"):
		return {"movement": live["movement"], "subpixel": live["subpixel"]}
	var m := stored_motion()
	return m if not m.is_empty() else {"movement": "smooth", "subpixel": true}


## The tabbed page on its Settings tab, which shows the settings in force.
func open_settings() -> void:
	open_tabbed("settings")


## Zoom scope: the viewer's stored choice, else on.
func current_scope_enabled() -> bool:
	return bool(settings.get_value("view", "zoom_scope", true))


func _on_scope_changed(enabled: bool) -> void:
	settings.set_value("view", "zoom_scope", enabled)
	settings.save(settings_path)
	if world_view.has_method("set_scope_enabled"):
		world_view.set_scope_enabled(enabled)


## Fine models: a stored viewer preference, else on (Wrysk 2026-10-25: "turn it on now"; the
## renderer config's own default stays off, so captures and timing runs are unchanged).
func current_fine_enabled() -> bool:
	return settings.get_value("view", "fine", FINE_DEFAULT)


func _on_fine_changed(enabled: bool) -> void:
	settings.set_value("view", "fine", enabled)
	settings.save(settings_path)
	world_view.set_fine_enabled(enabled)


## Fine detail ("normal" or "fine"): a stored viewer preference, else the renderer config.
func current_fine_detail() -> String:
	return settings.get_value("view", "fine_detail", world_view.fine_detail())


func _on_fine_detail_changed(detail: String) -> void:
	settings.set_value("view", "fine_detail", detail)
	settings.save(settings_path)
	world_view.set_fine_detail(detail)


## AA-SETTINGS: the [view] `sampling` key marks a file written since the render scale became its
## own setting (2). A file without it is older: there the scale applied under Smooth alone, and a
## stored scale below 100 beside four samples was ignored. Such a file is set to 100 % once, so its
## picture stays as it was; the mark is kept in memory and saved with the next change of any
## setting (a file with nothing to upgrade is not written now).
const SAMPLING_SETTINGS := 2


func _upgrade_sampling() -> void:
	if int(settings.get_value("view", "sampling", 1)) >= SAMPLING_SETTINGS:
		return
	var old_four: bool = settings.get_value("view", "antialiasing", "") == "four_samples"
	var scale = settings.get_value("view", "render_scale", 100)
	settings.set_value("view", "sampling", SAMPLING_SETTINGS)
	if old_four and scale is int and scale < 100:
		settings.set_value("view", "render_scale", 100)
		settings.save(settings_path)


func current_antialiasing() -> String:
	return world_view.antialiasing() if world_view.has_method("antialiasing") else "smooth"


func _on_antialiasing_changed(choice: String) -> void:
	world_view.set_antialiasing(choice)
	settings.set_value("view", "antialiasing", choice)
	settings.save(settings_path)


func current_render_scale() -> int:
	return world_view.render_scale() if world_view.has_method("render_scale") else 100


func _on_render_scale_changed(choice: int) -> void:
	world_view.set_render_scale(choice)
	settings.set_value("view", "render_scale", choice)
	settings.save(settings_path)


func current_vine_fine() -> bool:
	return world_view.vine_fine() if world_view.has_method("vine_fine") else true


func _on_vine_fine_changed(enabled: bool) -> void:
	world_view.set_vine_fine(enabled)
	settings.set_value("view", "vine_fine", enabled)
	settings.save(settings_path)


func current_sun_shadows() -> String:
	return world_view.sun_shadows() if world_view.has_method("sun_shadows") else "map"


func _on_sun_shadows_changed(choice: String) -> void:
	world_view.set_sun_shadows(choice)
	settings.set_value("view", "sun_shadows", choice)
	settings.save(settings_path)


## CAM: Fixed Camera (the locked orthographic view, for ambient mode): the viewer's stored
## choice, off when never made (the free camera is the live world's default).
func current_fixed_camera() -> bool:
	return bool(settings.get_value("view", "fixed_camera", false))


func _on_fixed_camera_changed(on: bool) -> void:
	settings.set_value("view", "fixed_camera", on)
	settings.save(settings_path)
	if world_view.has_method("set_camera_locked"):
		world_view.set_camera_locked(on)


## HDR-OUTPUT: display output and paper white / peak nits knobs (off by default).
func current_hdr_output() -> bool:
	if world_view != null and world_view.has_method("hdr_output"):
		return bool(world_view.hdr_output().get("enabled", false))
	return bool(settings.get_value("view", "hdr_output", false))


func current_hdr_paper_white() -> float:
	if world_view != null and world_view.has_method("hdr_output"):
		return float(world_view.hdr_output().get("paper_white_nits", 200.0))
	return float(settings.get_value("view", "hdr_paper_white_nits", 200.0))


func current_hdr_peak_nits() -> float:
	if world_view != null and world_view.has_method("hdr_output"):
		return float(world_view.hdr_output().get("peak_nits", 1000.0))
	return float(settings.get_value("view", "hdr_peak_nits", 1000.0))


func _on_hdr_output_changed(on: bool) -> void:
	var pw := current_hdr_paper_white()
	var peak := current_hdr_peak_nits()
	if world_view != null and world_view.has_method("set_hdr_output"):
		world_view.set_hdr_output(on, pw, peak)


func _on_hdr_paper_white_changed(nits: float) -> void:
	var on := current_hdr_output()
	var peak := current_hdr_peak_nits()
	if world_view != null and world_view.has_method("set_hdr_output"):
		world_view.set_hdr_output(on, nits, peak)


func _on_hdr_peak_nits_changed(nits: float) -> void:
	var on := current_hdr_output()
	var pw := current_hdr_paper_white()
	if world_view != null and world_view.has_method("set_hdr_output"):
		world_view.set_hdr_output(on, pw, nits)


## Animal style ("skin" or "live": how rigged fine animals draw): a stored viewer preference,
## else the renderer config.
func current_fine_animal_draw() -> String:
	return settings.get_value("view", "fine_animal_draw", world_view.fine_animal_draw())


func _on_fine_draw_changed(draw: String) -> void:
	settings.set_value("view", "fine_animal_draw", draw)
	settings.save(settings_path)
	world_view.set_fine_animal_draw(draw)


## The particle level in force: the viewer's stored one, else what the renderer's config
## reads as, else (no renderer yet) Medium, what `[particles]` reads as by default since the
## colony looks were picked (2026-10-25, `ParticleConfig::default`).
func current_particle_level() -> String:
	if settings.has_section_key("view", "particles"):
		return settings.get_value("view", "particles", "off")
	var live: String = world_view.particle_level() if world_view.has_method("particle_level") else ""
	return live if live != "" else "medium"


func _on_particles_changed(level: String) -> void:
	settings.set_value("view", "particles", level)
	settings.save(settings_path)
	if world_view.has_method("set_particle_level"):
		world_view.set_particle_level(level)


func _on_motion_changed(movement: String, subpixel: bool) -> void:
	settings.set_value("animals", "movement", movement)
	settings.set_value("animals", "subpixel", subpixel)
	settings.save(settings_path)
	world_view.set_animal_motion(movement, subpixel)


# --- Saves --------------------------------------------------------------------------

## Save the running world into slot `name` (new or overwriting): "" once asked, or why
## not. The outcome arrives as a notice.
func save_slot(name: String) -> String:
	if busy() != "":
		return "Wait for the %s to finish." % busy()
	if not has_world():
		return "No world is running."
	var problem: String = saves.name_problem(name)
	if problem != "":
		return problem
	if saves.is_autosave(name):
		return "This name belongs to a world autosave. Choose a snapshot name."
	var dir: String = saves.begin(name)
	_save_serial += 1
	var serial := _save_serial
	pending_save = {"name": name, "dir": dir, "thumb": null, "backdrop": {}, "home": String(session.home()).get_file(),
		"serial": serial, "thumb_wait": false, "saved_frame": -1, "job": 0, "camera": _camera_pose(), "ai": _ai_identity()}
	# `--headless` renders nothing: no thumbnail rather than a blank one. The thumbnail comes
	# back from the GPU a frame or two later; the save waits for it before it is committed.
	if world_view.has_method("capture") and DisplayServer.get_name() != "headless":
		pending_save["thumb_wait"] = true
		if not _capture_thumbnail(func(image: Image, backdrop: Dictionary): _on_save_thumbnail(serial, image, backdrop)):
			pending_save["thumb_wait"] = false
	session.save(dir)
	slots.say("Saving \"%s\"…" % name)
	return ""


func load_slot(name: String) -> void:
	if busy() != "":
		notices.add("Wait for the %s to finish." % busy(), true)
		return
	if saves.name_problem(name) != "" or not saves.exists(name):
		notices.add("There is no save called \"%s\"." % name, true)
		return
	# The running world's own autosave is its restore point: saving first would write the
	# world as it is now over it, and then load that.
	if has_world() and name != running_autosave():
		queued_load = name
		_open_loading(name, "Saving this world, then opening \"%s\"…" % name, ["save", "read", "rebuild", "view"])
		_request_autosave("load")
		return
	_load_now(name)


## The slot the running world's automatic saves go to, as world_save.rs
## `autosave_slot_of` picks it: "" when that is not a slot under this root.
func running_autosave() -> String:
	var home := String(session.home())
	if home == "":
		return "Autosave"
	if home.get_base_dir() not in [saves.root, saves.staging]:
		return ""
	var name := home.get_file()
	return name if name.ends_with(Saves.AUTOSAVE_SUFFIX) else name + Saves.AUTOSAVE_SUFFIX


func _load_now(name: String) -> void:
	# Never an empty or invalid name: its path would be the saves root itself.
	if saves.name_problem(name) != "":
		_close_loading(true)
		notices.add("Couldn't load: no save was chosen.", true)
		return
	thumbnail_handoff = {"session": session.status()["generation"], "frame": world_view.get("frame_generation")}
	pending_load = name
	busy_label.text = "Opening \"%s\"…" % name
	_open_loading(name, "Opening \"%s\"…" % name, ["read", "rebuild", "view"])
	load_bar.enter("read", Time.get_ticks_msec())
	if slots.visible:
		slots.say("Loading \"%s\"…" % name)
	# CAM-POSE: the world opens where its save left the camera: handed to the renderer before
	# the load is sent, so the world's first frame is drawn there. A save without one (or one
	# that does not read) drops any pose left over and opens framed.
	_load_pose = _open_at(SaveCamera.read(saves.path_of(name)))
	session.load_with_home(saves.path_of(name), saves.path_of(saves.home_of(name)))


# --- The loading screen (UI-LOAD) ---------------------------------------------------

## Cover the shell with the loading screen, saying `what`; the screen the load was asked
## from is hidden under it (and shown again if the load fails). Opened again while it is up,
## it only says the new words. `parts`: the load's parts for its bar (ui/load_bar.gd), taken
## when it opens.
func _open_loading(name: String, what: String, parts: Array = ["view"]) -> void:
	if _loading.is_empty():
		var from := ""
		if slots.visible:
			from = "slots"
		elif menu.visible:
			from = "menu"
		var key := _load_key(name)
		_loading = {"name": name, "from": from, "frame": world_view.get("frame_generation"), "installed_ms": -1,
			"key": key, "loads": int(_load_status().get("loads", 0))}
		load_bar.begin(parts, load_estimate_s(key), Time.get_ticks_msec())
		dialog.cancel()
		slots.visible = false
		menu.visible = false
		_hover_off()
	_loading["name"] = name
	# No world to show through the scrim (or none drawn yet): the title's stand-in picture.
	var drawn = world_view.get("frame_generation")
	# SAVE-BACKDROP: the save being opened shows its own picture there, when it has one.
	if not boot.visible:
		loading.open(what, not has_world() or (drawn != null and int(drawn) < 0),
			saves.path_of(name) if name != "" and saves.name_problem(name) == "" and saves.exists(name) else "")
	# LOAD-HOLD: held before the load or founding is sent on, so its install lands held.
	_sync_view_hold()


## The world is installed: the screen stays until the view draws it.
func _loading_installed() -> void:
	if not _loading.is_empty():
		var now := Time.get_ticks_msec()
		_loading["installed_ms"] = now
		# The session's own times for the read and the rebuild, when this load finished there.
		var l := _load_status()
		if int(l.get("loads", 0)) > int(_loading.get("loads", 0)):
			load_bar.measure("read", float(l.get("read_s", -1.0)))
			load_bar.measure("rebuild", float(l.get("rebuild_s", -1.0)))
		if _loading.get("key", "") == "":
			_loading["key"] = _size_key(l.get("size", []))
			load_bar.expect(load_estimate_s(_loading["key"]))
		load_bar.enter("view", now)
		_follow_loading()


## LOAD-PROGRESS: the session's report of the load under way (`Status.load`), {} from a
## session without one.
func _load_status() -> Dictionary:
	var l = session.status().get("load", {}) if session != null else {}
	return l if l is Dictionary else {}


## "WxHxD" of a size [w, h, d], or "" when it isn't known.
static func _size_key(size) -> String:
	if not (size is Array) or size.size() != 3 or int(size[0]) <= 0:
		return ""
	return "%dx%dx%d" % [int(size[0]), int(size[1]), int(size[2])]


## The world size of save slot `name` from its meta.json, or "" (a founded world: the
## session says it once installed).
func _load_key(name: String) -> String:
	if saves == null or saves.name_problem(name) != "":
		return ""
	var path: String = saves.path_of(name).path_join("meta.json")
	var text := FileAccess.get_file_as_string(path) if FileAccess.file_exists(path) else ""
	var meta = JSON.parse_string(text) if text != "" else null
	return _size_key(meta.get("size", [])) if meta is Dictionary else ""


## LOAD-PROGRESS: move the bar by the part under way, and name it under the bar.
func _drive_load_bar() -> void:
	if _loading.is_empty():
		return
	var now := Time.get_ticks_msec()
	var line := ""
	match load_bar.part:
		"save":
			load_bar.timed(now)
			line = "Saving this world…"
		"read", "rebuild":
			var l := _load_status()
			if l.is_empty():
				load_bar.timed(now)
			else:
				if l.get("part", "") == "rebuild":
					load_bar.enter("rebuild", now)
				var total := int(l.get("total", 0))
				if l.get("part", "") == load_bar.part and total > 0:
					load_bar.counted(float(l.get("done", 0)) / total)
			if load_bar.part == "read":
				line = "Reading the save…"
			else:
				var k := mini(int(l.get("done", 0)) + 1, int(l.get("total", 0)))
				line = "Rebuilding the world… (%d of %d: %s)" % [k, int(l.get("total", 0)), l.get("step", "")] \
					if int(l.get("total", 0)) > 0 and l.get("part", "") == "rebuild" else "Rebuilding the world…"
		"view":
			line = "Preparing the view…"
			var warm := _warm_progress()
			if not warm.is_empty() and not warm.get("ready", false) and int(warm.get("total", 0)) > 0:
				_loading["warm_seen"] = true
			if _loading.get("warm_seen", false) and int(warm.get("total", 0)) > 0:
				load_bar.counted(float(warm.get("done", 0)) / int(warm["total"]))
				if str(warm.get("phase", "")) != "":
					line = "Preparing the view… (%s)" % warm["phase"]
			else:
				load_bar.timed(now)
			# LOAD-FAIL: graphics that failed, or are slow, are said instead.
			var graphics := graphics_text(_graphics_state(), log_file_path())
			if graphics != "":
				line = graphics
		"done":
			return
	if boot.visible:
		boot.progress("PREPARING VIEW", load_bar.value)
	else:
		loading.show_progress(load_bar.value, line)


## The render thread's warm-up counter (`WorldRenderer.warm_progress()`: done, total, phase,
## ready), or {} while the renderer has none. A reading counts only once it has said "not
## ready" for this load: before that it may still be the last world's.
func _warm_progress() -> Dictionary:
	var r = world_view.get("renderer") if world_view != null else null
	if r == null or not (r is Object) or not r.has_method("warm_progress"):
		return {}
	var w = r.warm_progress()
	return w if w is Dictionary else {}


## Whether the view has drawn the new world: a frame of another generation than when the
## load began. A view that reports no frames (the stub) counts as drawn at once.
func _loading_drawn() -> bool:
	var now = world_view.get("frame_generation")
	if now == null:
		return true
	if boot.visible:
		return int(now) == int(session.status().generation)
	var before = _loading.get("frame")
	return before == null or int(now) != int(before)


func _follow_loading() -> void:
	_drive_load_bar()
	if int(_loading.get("installed_ms", -1)) < 0:
		return
	var waited := (Time.get_ticks_msec() - int(_loading["installed_ms"])) / 1000.0
	var drawn := _loading_drawn()
	if drawn or (waited >= loading_draw_wait_s and (not boot.visible or graphics_warns(_graphics_state()))):
		# LOAD-PROGRESS: the bar is full only now; each part's time is kept for the next load
		# of this size (the view's only when it was drawn, not given up on).
		load_bar.finish(Time.get_ticks_msec())
		if loading.visible:
			loading.show_progress(1.0, loading.part_says())
		var seconds: Dictionary = load_bar.measured.duplicate()
		if not drawn:
			seconds.erase("view")
		record_load_s(_loading.get("key", ""), seconds)
		_close_loading(false)
	elif loading.visible and waited >= LOADING_NOTE_S and not _loading.get("noted", false) \
			and str(_graphics_state().get("state", "")) != "failed":
		_loading["noted"] = true
		loading.open(loading.said() + "\nPreparing the view for the first time on this build can take a minute.", false)


## Clear the loading screen. `failed`: the load didn't happen; the screen it was asked from
## comes back (the caller says why, in a notice and on the slots' status line).
func _close_loading(failed: bool) -> void:
	if _loading.is_empty():
		return
	var from: String = _loading.get("from", "")
	_loading = {}
	loading.close()
	if boot.visible and not failed:
		boot.ready_to_play()
	_sync_view_hold()
	if not failed:
		return
	if from == "slots":
		slots.visible = true
		slots.refresh()
	elif from == "menu" or not has_world():
		open_menu()


## **LOAD-HOLD** (Wrysk, 2026-12-05: "can we pause the sim until the world finishes
## loading?"): the world does not step while the shell waits for a world to be shown, so the
## view's load (pipeline compiles, the first encode, the first picture) has the CPU. Held while
## the loading screen is up (it comes down on the new world's first drawn frame, a failed or
## cancelled load, or LOADING_DRAW_WAIT_S) and while the picker founds a world (from
## `found_candidate` until `on_founded` opens the loading screen, or the founding fails or is
## cancelled). Asked again every frame, so no way the screen comes down can leave it held.
## Separate from the player's pause (`set_player_paused`): neither reads nor changes it, and
## shows no paused badge.
func _view_wait() -> bool:
	if boot.visible or (loading != null and loading.visible):
		return true
	return picker != null and picker.has_method("is_founding") and picker.is_founding()


func _sync_view_hold() -> void:
	_set_view_hold(_view_wait())


func _set_view_hold(on: bool) -> void:
	# A session without the hold (an older extension, a test's fake) runs as before.
	if session != null and session.has_method("set_view_hold"):
		session.set_view_hold(on)


## What the loading screen says, or "" while it is down (tests and pictures).
func loading_says() -> String:
	return loading.said() if loading.visible else ""


func renamed_slot(from: String, to: String) -> void:
	if String(session.home()).get_file() == from:
		session.attach_home(saves.path_of(to))
	if settings.get_value("shell", "last_slot", "") == from:
		_remember_slot(to)
	notices.add("Renamed \"%s\" to \"%s\"." % [from, to])


func deleting_active_world(name: String) -> bool:
	return has_world() and String(session.home()).get_file() == name


func deleted_slot(name: String) -> void:
	if deleting_active_world(name):
		# The world goes: the drone view goes with it, and the standard interface is back.
		world_view.set_drone(false)
		session.close()
		inspect.close()
		close_all()
		# The close command takes effect on the sim thread; title mode is immediate.
		menu.open(false, _continue_save())
	if settings.get_value("shell", "last_slot", "") == name:
		_remember_slot("")
	notices.add("Deleted \"%s\"." % name)


func _request_autosave(reason: String) -> void:
	var problem: String = session.autosave()
	if problem != "":
		_autosave_failed(reason, problem)
		return
	pending_autosave = reason
	busy_label.text = "Saving the world before quitting…" if reason == "quit" else "Saving the world…"


func _on_autosave_notice(n: Dictionary) -> void:
	var requested: bool = n.get("requested", false)
	var reason := pending_autosave if requested else ""
	if requested:
		pending_autosave = ""
	if n.get("kind", "") == "autosave_failed":
		# Only the save a load or quit asked for decides it; a periodic one failing leaves
		# them waiting for their own.
		_autosave_failed(reason, n.get("text", ""))
		return
	# CAM-POSE: the running world's autosave keeps the camera as it is now that it is done.
	if n.get("path", "") == String(session.home()):
		SaveCamera.write(n["path"], _camera_pose())
		var err := SaveAI.write(n["path"], _ai_identity())
		if err != OK:
			_autosave_failed(reason, "Couldn't save the AI identity: " + error_string(err))
			return
	if DisplayServer.get_name() != "headless" and n.get("path", "") == String(session.home()):
		pending_thumbnail = {"path": n["path"], "generation": session.status()["generation"]}
	if reason == "load" and not quit_after_save:
		var name := queued_load
		queued_load = ""
		_load_now(name)
	if reason == "quit":
		quit_save_done = true
	if reason == "initial":
		notices.add("A new world. Autosave ready.")
	if slots.visible:
		slots.refresh()


## An autosave failed. `reason` is what asked for it ("" for a periodic one): only what
## waited on that save is dropped. A failed quit save offers to quit without saving.
func _autosave_failed(reason: String, text: String) -> void:
	notices.add("Autosave failed: %s" % text, true)
	slots.say("Autosave failed: %s" % text)
	match reason:
		"load":
			queued_load = ""
			_close_loading(true)
		"quit":
			quit_after_save = false
			quit_save_done = false
			open_menu()
			dialog.ask("The world couldn't be saved before quitting: %s\n\nQuit without saving?" % text,
				"Quit without saving", func(_t):
					quit_unsaved()
					return "")


## Quit at once, without saving the world.
func quit_unsaved() -> void:
	quit_after_save = false
	quit_save_done = false
	quit_called = true
	quit_hook.call()


## CAM-POSE: the regular camera's pose to keep with a save (world_view.gd `orbit_pose`); {} from
## a view without it.
func _camera_pose() -> Dictionary:
	return world_view.orbit_pose() if world_view.has_method("orbit_pose") else {}


## CAM-POSE: the next world installed opens at `pose` ({} drops one); whether the view took it.
func _open_at(pose: Dictionary) -> bool:
	return world_view.open_at(pose) if world_view.has_method("open_at") else false


## Whether the view shows a frame a thumbnail can be taken from: never the previous world's
## frame while its replacement is still rendering.
func _thumbnail_ready() -> bool:
	var generation = world_view.get("frame_generation")
	if generation == null or int(generation) < 0 or not world_view.get("lighting_ready"):
		return false
	# Hosted has its own generation counter; compare it to the frame before the handoff,
	# while the session counter tells us whether that handoff has installed a world yet.
	if not thumbnail_handoff.is_empty() and session.status()["generation"] > thumbnail_handoff["session"]:
		if generation == thumbnail_handoff["frame"]:
			return false
		thumbnail_handoff = {}
	return true


## The thumbnail of the world as shown now, waiting on the GPU for it; null when there is none
## to take (`_thumbnail_ready`). The saves take theirs with `_capture_thumbnail`.
func _current_thumbnail() -> Image:
	return world_view.capture(THUMB) if _thumbnail_ready() else null


## Ask for the thumbnail of the world as shown now without waiting on the GPU: `done(thumb,
## backdrop)` gets it once it is read back (at once on the CPU path, or from a view with no
## asynchronous capture), with the view's makings of the save's backdrop from the same frame
## (world_view.gd `backdrop_source`; {} from a view that gives none). False, and `done` never
## called, when there is none to take (`_thumbnail_ready`). `done` itself goes to the view (no
## wrapper), so it stops being valid when the shell is freed (REVIEW-APP-FIX).
func _capture_thumbnail(done: Callable) -> bool:
	if not _thumbnail_ready():
		return false
	if world_view.has_method("capture_pair_async"):
		world_view.capture_pair_async(THUMB, done, _backdrop_width())
	elif world_view.has_method("capture_async"):
		world_view.capture_async(THUMB, done.bind({}))
	else:
		done.call(world_view.capture(THUMB), {})
	return true


## A view's backdrop makings (world_view.gd `backdrop_source`) with the size and quality the
## save files' thread makes the backdrop at (shell.cfg `[saves]`); {} for none.
func _backdrop_makings(source: Dictionary) -> Dictionary:
	if source.is_empty():
		return {}
	var makings := source.duplicate()
	makings["width"] = _backdrop_width()
	makings["quality"] = clampf(float(settings.get_value("saves", "backdrop_quality", BACKDROP_QUALITY)), 0.0, 1.0)
	return makings


func _backdrop_width() -> int:
	return maxi(int(settings.get_value("saves", "backdrop_width", BACKDROP_WIDTH)), 1)


## A manual save's thumbnail (and its backdrop's makings) has come back: kept for its commit,
## which goes ahead now if the session has already saved the world.
func _on_save_thumbnail(serial: int, image: Image, backdrop := {}) -> void:
	if pending_save.get("serial", -1) != serial or not pending_save.get("thumb_wait", false):
		return
	pending_save["thumb"] = image
	pending_save["backdrop"] = _backdrop_makings(backdrop) if image != null else {}
	pending_save["thumb_wait"] = false
	if pending_save["saved_frame"] >= 0:
		_commit_save()


## How many frames a saved world waits for its thumbnail to come back from the GPU before it
## is committed without one (a bound only: it comes back within a few frames).
const THUMB_WAIT_FRAMES := 120


func _save_thumbnail_overdue() -> void:
	if pending_save.is_empty() or not pending_save.get("thumb_wait", false) or pending_save["saved_frame"] < 0:
		return
	if Engine.get_process_frames() - int(pending_save["saved_frame"]) > THUMB_WAIT_FRAMES:
		push_warning("The thumbnail for \"%s\" did not come back from the GPU; saving it without one." % pending_save["name"])
		pending_save["thumb_wait"] = false
		_commit_save()


## Put the saved world in its slot, off the app's thread (save_files.gd); the outcome comes to
## `_on_file_done`.
func _commit_save() -> void:
	# CAM-POSE: the camera as it was when the save was asked, in the save before it is moved
	# into its slot (no file in the locked view or without the free camera's frames).
	SaveCamera.write(pending_save["dir"], pending_save.get("camera", {}))
	var err := SaveAI.write(pending_save["dir"], pending_save["ai"])
	if err != OK:
		_on_notice({"kind": "save_failed", "path": pending_save["dir"], "text": "Couldn't save the AI identity: " + error_string(err)})
		return
	pending_save["job"] = saves.files.submit(saves.commit_job(pending_save["name"], pending_save["thumb"], pending_save["home"],
		pending_save.get("backdrop", {})))


## A save's file work has finished on the save files' thread.
func _on_file_done(r: Dictionary) -> void:
	match r.get("kind", ""):
		"commit":
			if pending_save.is_empty() or r["id"] != pending_save.get("job", 0):
				return
			var name: String = pending_save["name"]
			var problem: String = r["problem"]
			pending_save = {}
			if problem == "":
				notices.add("Saved \"%s\"." % name)
				slots.say("Saved \"%s\"." % name)
			else:
				notices.add("Save failed: " + problem, true)
				slots.say("Save failed: " + problem)
			if slots.visible:
				slots.refresh()
		"thumb":
			if r["id"] != _thumbnail_job:
				return
			_thumbnail_job = 0
			var err: int = r["error"]
			if err != OK:
				notices.add("Thumbnail could not be saved: " + error_string(err), true)
			elif slots.visible:
				slots.refresh()


## A thumbnail follows a completed save once its current world is visible; saving and
## quitting keep progressing independently of the renderer.
## None is started once the app is quitting: the quit tears down the view and the shell, and a
## readback in flight would come back to them freed (REVIEW-APP-FIX).
func _refresh_autosave_thumbnail() -> void:
	if pending_thumbnail.is_empty() or quit_after_save or quit_called:
		return
	var path: String = pending_thumbnail["path"]
	if String(session.home()) != path or session.status().get("generation", -1) != pending_thumbnail["generation"] or not DirAccess.dir_exists_absolute(path):
		pending_thumbnail = {}
		return
	if _thumbnail_reading and Engine.get_process_frames() - _thumbnail_read_frame > THUMB_WAIT_FRAMES:
		push_warning("An autosave thumbnail did not come back from the GPU; asking again.")
		_thumbnail_reading = false
	if busy() != "" or _thumbnail_reading:
		return
	var asked := pending_thumbnail
	_thumbnail_read += 1
	var read := _thumbnail_read
	_thumbnail_reading = true
	_thumbnail_read_frame = Engine.get_process_frames()
	if not _capture_thumbnail(func(image: Image, backdrop: Dictionary): _on_autosave_thumbnail(asked, image, read, backdrop)):
		_thumbnail_reading = false


## The thumbnail asked for `asked` (reading number `read`; -1: whichever is current) has come
## back, with its backdrop's makings: written into the autosave off the app's thread, if that
## autosave is still the one wanted and still the running world's, the app is not quitting and
## the readback brought a picture (a failed one leaves the autosave's pictures as they are).
func _on_autosave_thumbnail(asked: Dictionary, image: Image, read := -1, backdrop := {}) -> void:
	if read >= 0 and read != _thumbnail_read:
		return
	_thumbnail_reading = false
	if pending_thumbnail != asked:
		return
	pending_thumbnail = {}
	var path: String = asked["path"]
	if String(session.home()) != path or session.status().get("generation", -1) != asked["generation"]:
		return
	if quit_after_save or quit_called or image == null or image.is_empty():
		return
	_thumbnail_job = saves.files.submit(saves.thumb_job(path, image, _backdrop_makings(backdrop)))


func request_quit() -> void:
	if quit_after_save:
		return
	# The map editor has no autosave: a map with unsaved changes asks first, as a failed quit
	# save does, and Cancel stays in the editor to save it there (APP-QUIT).
	if editor_mode and map_editor.unsaved():
		dialog.ask("This map has unsaved changes.\n\nQuit without saving?", "Quit without saving", func(_t):
			_quit_after_save()
			return "")
		return
	_quit_after_save()


## Quit once the world (if one runs) has saved.
func _quit_after_save() -> void:
	if quit_after_save:
		return
	session.cancel()
	session.pause()
	# QUIT-COMPILE: a world still being opened has nothing to save (the one before it was
	# saved before the load began), so with shaders compiling the app leaves now.
	if pending_load != "" and _compiling():
		quit_called = true
		quit_hook.call()
		return
	quit_after_save = true
	quit_save_done = false
	# The menu goes away while the world saves (Wrysk 10-25, of loading: "it should make the
	# menu go away too"), so the busy panel's "Saving the world before quitting…" shows; it
	# sat under the menu before. A failed save opens the menu again with its question.
	if has_world():
		close_all()


## Leave the app, everything saved. QUIT-COMPILE (Wrysk 2026-12-05: quitting during the
## first shader compile hung with nothing on screen): the extension's unload joins a shader
## compile, a minute or more cold, and one in the driver cannot be stopped; so while one
## runs the process ends at once instead. The pipelines being compiled then are compiled
## again next start; those finished were saved to the cache as they went.
func _leave() -> void:
	if _compiling():
		hard_quit_hook.call()
	else:
		get_tree().quit()


func _compiling() -> bool:
	return ClassDB.class_exists("WorldRenderer") and ClassDB.class_has_method("WorldRenderer", "compiling") \
		and WorldRenderer.compiling()


func _notification(what: int) -> void:
	if what == NOTIFICATION_WM_CLOSE_REQUEST:
		request_quit()


func _on_notice(n: Dictionary) -> void:
	var kind: String = n.get("kind", "")
	match kind:
		"saved":
			if pending_save.is_empty() or n.get("path", "") != pending_save["dir"]:
				return
			pending_save["saved_frame"] = Engine.get_process_frames()
			if not pending_save["thumb_wait"]:
				_commit_save()
		"save_failed":
			if pending_save.is_empty() or n.get("path", "") != pending_save["dir"]:
				return
			var name: String = pending_save.get("name", "")
			if not pending_save.is_empty():
				saves.discard(pending_save["dir"])
			pending_save = {}
			notices.add("Save failed: %s" % n.get("text", ""), true)
			slots.say("Save of \"%s\" failed: %s" % [name, n.get("text", "")])
			if slots.visible:
				slots.refresh()
		"loaded":
			var name := pending_load
			pending_load = ""
			_set_ai(SaveAI.read(saves.path_of(name)) if name != "" else SaveAI.factory())
			if name != "":
				_remember_slot(saves.home_of(name))
			notices.add("Loaded \"%s\"." % name if name != "" else "Loaded.")
			_colony_new_world()
			inspect.close()
			close_all()
			# CAM-POSE: opening at its save's pose, the renderer frames the new world there.
			if _load_pose:
				world_view.reset_framing(true)
			else:
				world_view.reset_framing()
			_load_pose = false
			set_player_paused(false)
			_loading_installed()
			if not DirAccess.dir_exists_absolute(String(session.home())):
				_request_autosave("attach")
		"load_note":
			notices.add(str(n.get("text", "")))
		"load_failed":
			var name := pending_load
			pending_load = ""
			if _load_pose:
				_open_at({})
			_load_pose = false
			_close_loading(true)
			var text := "Couldn't load \"%s\": %s" % [name, n.get("text", "")]
			notices.add(text, true)
			if slots.visible:
				slots.say(text)
				slots.refresh()
			elif not has_world() and not picker.visible:
				open_menu()


# --- New worlds ---------------------------------------------------------------------

## Only the menu button opts into naming. Scripts can use open_picker, found_candidate
## and on_founded directly, including in a window.
func _picker_founding_started() -> void:
	if _player_picker:
		boot.open(settings.get_value("shell", "boot_stream_seen", false))


func _picker_founding_failed() -> void:
	if boot.visible:
		boot.hide()
		boot.set_process(false)
		picker.focus_first()


func _start_waking() -> void:
	_sync_view_hold()
	# The player flies this drone even if their orbit view is normally locked.
	_restore_fixed_camera = world_view.locked_view()
	if _restore_fixed_camera:
		world_view.set_camera_locked(false)
	waking.show()
	if not world_view.set_drone(true):
		# The load screen also dismisses on a graphics failure. Leave its notice accessible.
		waking.hide()
		if _restore_fixed_camera:
			world_view.set_camera_locked(true)
			_restore_fixed_camera = false
		return
	_restore_dev_panel = dev_panel.visible
	dev_panel.hide()
	world_view.input_enabled = false
	busy_panel.hide()
	waking.start(world_view, drone_screen)


func _hand_over_drone() -> void:
	dev_panel.visible = _restore_dev_panel
	if not settings.get_value("shell", "waking_seen", false):
		settings.set_value("shell", "waking_seen", true)
		settings.save(settings_path)
	world_view.input_enabled = not overlay_open() and not _typing()


func _remember_boot() -> void:
	settings.set_value("shell", "boot_stream_seen", true)
	settings.save(settings_path)


func _ai_identity() -> Dictionary:
	return {"name": drone_screen.ai_name, "colour": "#" + drone_screen.ink.to_html(false).to_upper()}


func _set_ai(identity: Dictionary) -> void:
	drone_screen.ai_name = identity.name
	drone_screen.ink = Color(identity.colour)


func _boot_confirmed() -> void:
	# If the picker is still founding, on_founded installs this choice with the new world.
	if not picker.is_founding():
		_set_ai(boot.identity())
		_request_autosave("initial")


## Found candidate `i` on its own terrain: "" once it has started, or why not. The
## picker follows it (`session.founding()`) and calls `on_founded` when it runs.
func found_candidate(i: int, map_dir := "", map_spec := {}) -> String:
	if busy() != "":
		return "Wait for the %s to finish." % busy()
	var before := {"session": session.status()["generation"], "frame": world_view.get("frame_generation")}
	var home: String = saves.path_of(saves.new_home())
	var problem: String = (session.promote_into(i, home) if map_dir == ""
		else session.found_map_into(map_dir, map_spec, home))
	if problem == "":
		thumbnail_handoff = before
		_found_frame = before["frame"]
		# LOAD-HOLD: the founded world is held from its install (the picker founds it, then
		# the loading screen waits for its first picture); `_sync_view_hold` lets it go.
		_set_view_hold(true)
	return problem


## The picked world is founded and installed: close everything over it and run it.
func on_founded(_founding: Dictionary) -> void:
	# UI-LOAD: the picker showed the founding's own progress; from here until the new world
	# is drawn, the loading screen.
	var home := String(session.home()).get_file()
	_open_loading(home, "Opening the new world \"%s\"…" % home, ["view"])
	_loading["frame"] = _found_frame
	_colony_new_world()
	inspect.close()
	close_all()
	world_view.reset_framing()
	set_player_paused(false)
	_remember_slot(String(session.home()).get_file())
	_set_ai(boot.identity() if boot.visible and boot.accepted else SaveAI.factory())
	if not boot.visible or boot.accepted:
		_request_autosave("initial")
	_loading_installed()


## A new world is installed: colony mode follows its colonists again, with a fresh log.
func _colony_new_world() -> void:
	colony_forced = null
	colony_seen = false
	_colony_check = COLONY_CHECK_S
	colony.reset()
	_sync_colony_mode()


# --- Inspect ------------------------------------------------------------------------

func _on_hovered(id: int) -> void:
	_hovered = id
	if id < 0 or overlay_open() or not standard_hud.visible:
		_hover_off()
		return
	var q = session.query("animal", {"id": id})
	var body = q.get("animal") if q is Dictionary else null
	if not (body is Dictionary):
		_hover_off()
		return
	tooltip_label.text = "%s  ·  %s" % [body.get("label", "?"), body.get("stage", "")]
	tooltip.reset_size()
	tooltip.visible = true


func _hover_off() -> void:
	tooltip.visible = false


## An animal picked: a click in the world (CAM-FOLLOW, Wrysk 12-10, card 20261210-49sdw: "A
## click only picks") opens its panel and highlights it, and the camera stays where it is;
## opening the panel on another animal stops a follow. `go`: an explicit "go there" (Show in
## world, the Colonists tab's Follow) also follows it.
func _on_clicked(id: int, go := false) -> void:
	_click_animal = id
	if overlay_open():
		return
	if drone_screen.visible:
		drone_screen.pick(id)
		return
	if id < 0:
		inspect.close()
		return
	inspect.open(id)
	world_view.set_highlight(id)
	if go:
		world_view.follow(id)
	elif world_view.following >= 0 and world_view.following != id:
		world_view.stop_follow()
	inspect.set_following(world_view.following == id)
	# A colonist picked in the world slides the HUD's rail out to the table on it.
	if colony.active:
		colony.pick_colonist(id)


## COLONY-WINDOW: the voxel under a world click (the view emits it after `animal_clicked`). A
## click that picked no animal asks the colony HUD which building is there: a crafting building
## (or a store) opens the colony window on it. Animal picking is unchanged.
func _on_cell_clicked(cell: Vector3i) -> void:
	if not standard_hud.visible or _click_animal >= 0 or overlay_open() or not colony.active:
		return
	colony.pick_building_at(cell)


## CAM-FOLLOW: the inspect panel's Follow button and F: follow its animal, or stop when the
## camera already follows it.
func toggle_follow() -> void:
	if not inspect.visible or inspect.animal_id < 0 or inspect.dead:
		return
	if world_view.following == inspect.animal_id:
		world_view.stop_follow()
	else:
		world_view.follow(inspect.animal_id)
	inspect.set_following(world_view.following == inspect.animal_id)


func _on_inspect_closed() -> void:
	world_view.set_highlight(-1)
	world_view.stop_follow()
