extends PanelContainer
## **Dev panel** (DEV-PANEL, Wrysk 2026-12-05: "it would be useful in dev to be able to toggle
## game settings and see how they affect the output in real time. its very hard to see with
## how much space the settings window takes up and with the halftone background fade"). A
## narrow strip on one edge of the screen (right by default; its button moves it to the
## other), opened and closed by the apostrophe (main.gd `shell_dev_panel`). No fade, no scrim
## and no pause: the world keeps running, stays in view and takes the pointer everywhere but
## over this strip; the strip's controls never take the keyboard focus, so the camera's keys
## keep working while it is open. The dev theme as it is (`ui/theme.tres`), plain rows.
##
## At the top, what the view costs: the world's camera pictures a second and the time per
## picture (`WorldRenderer.stats()`'s `free_frames`, as `--print-world-fps` counts them), the
## GPU's time per picture (its `free_gpu_ms` over them), the pictures the view put on screen a
## second (its `frames_shown`) and Godot's loop.
##
## Under it, what the simulation costs (TOP-BAR, Wrysk 2026-12-07: "the dev panel is missign sim
## tick speed + ms"): the ticks it stepped a second over about the last second, the rate the
## speed in force asks for (20 ticks a second at 1×), and the milliseconds a tick took, the mean
## and the slowest over that second (the session's `tick_costs()`).
##
## Pinned rows sit above the folding groups, always in declaration order. Only changing the
## layout writes [dev_panel] pins (row names) and unfolded (group names) to the shell settings.
##
## The rows come from one list, `declare_rows()`: a row is one Dictionary, so adding one is
## one entry there. Keys:
##   section  "Settings" (mirrors a Settings tab row) or "Dev" (no Settings counterpart)
##   group    the folding group (defaults to the section for Settings)
##   name     the row's words, also its unique pin key
##   type     "toggle" (a switch), "stops" (a stepped slider, as the Settings tab's dot
##            sliders), "options" (an option list) or "slider" (`range`: [min, max, step])
##   options  for "stops" and "options": [[value, words], ...]
##   get      Callable -> the value in force; null when not known (an option list then shows
##            no choice until one is made)
##   set      Callable(value): applies it
##   mode     "live" (from the next frame) or "restart" (when the renderer starts again);
##            a "restart" row is marked so
##   enabled  optional Callable -> bool (greyed while false)
##   tip      optional tooltip
## A Settings row's `set` is the very handler main.gd connects to the Settings tab's signal,
## and its `get` the shell's `current_*` the tab reads, so the two never disagree: a change
## here is stored in the shell's settings file as the tab stores it, the tab shows it when
## opened (or at once, if it is open), and the tab's changes show here. Dev rows store
## nothing, except where the shell's settings file already holds the switch and reads it at
## start ([view] ray_queries, frame_handoff, dot_font).
##
## DEV-ROWS (Wrysk 2026-12-06): the renderer's hidden presentation options, each a row on its
## config key (`_option_row`): `WorldRenderer.set_render_option(key, value)` checks the value
## as the config file's would be and applies it, and `render_option(key)` reads back the value
## in force, so these rows show the config's own value from the start. Rock, meadow, haze and
## horizon take a change from the next picture; the rest the next world loaded (marked
## "restart"). Nothing is written to any file; a choice lasts the run.

const SettingsPage := preload("res://ui/settings.gd")
const TopBarScript := preload("res://ui/top_bar.gd")
const DotFont := preload("res://ui/neon/dot_font.gd")
const DEFAULT_PINS := ["Dot font", "Full weather", "Sensor: nearby animals"]

## The strip's width and its gap to the screen's edges, in UI pixels (the UI is 1:1 at
## 1920×1080 and above, `ui/window_fit.gd`).
const WIDTH := 340.0
const EDGE := 12.0
## Seconds between readouts, and between re-reading the rows while open.
const READOUT_S := 0.5
## TOP-BAR: the span the simulation's readout averages over, seconds, and the sim's ticks a
## second at 1× (cubarium_voxel::TICK_HZ).
const SIM_S := 1.0
const TICK_HZ := 20.0

## The shell (main.gd).
var shell
## "right" or "left".
var dock := "right"
## The declared rows (`declare_rows()`), in order.
var rows: Array = []
## Dev rows with no getter in the renderer: the value last set here (this run only).
var dev_values := {}

## Row name -> row, control, words (Label or null), line and pin button.
var _controls := {}
var _pinned: VBoxContainer
var _pin_hint: Label
var _groups := {}
var _updating := false
var _readout: Label
var _scroll: ScrollContainer
var _list: VBoxContainer
var _dock_button: Button
var _readout_left := 0.0
var _stats_prev := {}
var _stats_at := 0
var _shown_prev := -1
var _sim: Label
var _sim_left := 0.0
var _sim_prev := {}
var _sim_at := 0


func _ready() -> void:
	visible = false
	focus_mode = Control.FOCUS_NONE
	var box := VBoxContainer.new()
	add_child(box)
	var head := HBoxContainer.new()
	box.add_child(head)
	var title := Label.new()
	title.text = "Dev panel"
	title.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	head.add_child(title)
	_dock_button = Button.new()
	_dock_button.focus_mode = Control.FOCUS_NONE
	_dock_button.pressed.connect(func(): set_dock("left" if dock == "right" else "right"))
	head.add_child(_dock_button)
	_readout = Label.new()
	_readout.theme_type_variation = &"Small"
	box.add_child(_readout)
	_sim = Label.new()
	_sim.name = "Sim"
	_sim.theme_type_variation = &"Small"
	box.add_child(_sim)
	_scroll = ScrollContainer.new()
	_scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_DISABLED
	_scroll.follow_focus = false
	box.add_child(_scroll)
	_list = VBoxContainer.new()
	_list.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_scroll.add_child(_list)
	_list.minimum_size_changed.connect(_fit, CONNECT_DEFERRED)
	rows = declare_rows()
	_build_list()
	_dock_button.text = _dock_words()
	if shell != null and shell.settings_page != null:
		# After the shell's own handler (connected first), so the rows show the stored value.
		for s in ["changed", "scope_changed", "particles_changed", "fine_changed", "fine_detail_changed",
				"render_scale_changed", "antialiasing_changed", "vine_fine_changed", "sun_shadows_changed",
				"fine_draw_changed", "fixed_camera_changed"]:
			shell.settings_page.connect(s, _refresh_if_open.unbind(2 if s == "changed" else 1))
	var parent := get_parent() as Control
	if parent != null:
		parent.resized.connect(_fit)


## The rows: the Settings tab's, in its order, then the Dev ones.
func declare_rows() -> Array:
	var view = shell.world_view if shell != null else null
	var motion := func() -> Dictionary: return shell.current_motion()
	return [
		{"section": "Settings", "name": "Movement", "type": "stops", "mode": "live",
			"options": _zip(SettingsPage.MOVEMENTS, ["Smooth", "Stepped"]),
			"get": func(): return motion.call()["movement"],
			"set": func(v): shell._on_motion_changed(v, motion.call()["subpixel"])},
		{"section": "Settings", "name": "Subpixel", "type": "toggle", "mode": "live",
			"get": func(): return motion.call()["subpixel"],
			"set": func(v): shell._on_motion_changed(motion.call()["movement"], v),
			"enabled": func(): return motion.call()["movement"] != "stepped"},
		{"section": "Settings", "name": "Zoom scope", "type": "toggle", "mode": "live",
			"get": shell.current_scope_enabled, "set": shell._on_scope_changed},
		{"section": "Settings", "name": "Particle effects", "type": "stops", "mode": "live",
			"options": _zip(SettingsPage.PARTICLE_LEVELS, ["Off", "Low", "Medium", "High"]),
			"get": shell.current_particle_level, "set": shell._on_particles_changed},
		{"section": "Settings", "name": "Fine models", "type": "toggle", "mode": "live",
			"get": shell.current_fine_enabled, "set": shell._on_fine_changed},
		{"section": "Settings", "name": "Fine detail", "type": "stops", "mode": "live",
			"options": _zip(SettingsPage.FINE_DETAILS, ["Normal", "Fine"]),
			"get": shell.current_fine_detail, "set": shell._on_fine_detail_changed},
		{"section": "Settings", "name": "Animal style", "type": "stops", "mode": "live",
			"options": _zip(SettingsPage.FINE_DRAWS, ["Skin", "Live"]),
			"get": shell.current_fine_animal_draw, "set": shell._on_fine_draw_changed},
		{"section": "Settings", "name": "Sun shadows", "type": "stops", "mode": "live",
			"options": _zip(SettingsPage.SUN_SHADOWS, ["Map", "Traced"]),
			"get": shell.current_sun_shadows, "set": shell._on_sun_shadows_changed},
		{"section": "Settings", "name": "Antialiasing", "type": "stops", "mode": "live",
			"options": _zip(SettingsPage.ANTIALIASING, ["Off", "Smooth", "4 samples"]),
			"get": shell.current_antialiasing, "set": shell._on_antialiasing_changed},
		{"section": "Settings", "name": "Render scale", "type": "stops", "mode": "live",
			"options": _zip(SettingsPage.RENDER_SCALES, ["100 %", "67 %", "50 %"]),
			"get": shell.current_render_scale, "set": shell._on_render_scale_changed},
		{"section": "Settings", "name": "Latticevine", "type": "stops", "mode": "live",
			"options": [[false, "Plain"], [true, "Fine"]],
			"get": shell.current_vine_fine, "set": shell._on_vine_fine_changed},
		{"section": "Settings", "name": "Fixed Camera", "type": "toggle", "mode": "live",
			"get": shell.current_fixed_camera, "set": shell._on_fixed_camera_changed},

		{"section": "Dev", "group": "Interface", "name": "Dot font", "type": "options", "mode": "live",
			"options": [["gridlite", "Gridlite"], ["ours", "Ours"]],
			"get": func(): return DotFont.in_force,
			"set": func(v): _store_dot_font(v),
			"enabled": func(): return DotFont.available(),
			"tip": "The dot font of titles, labels and keycaps: Gridlite PE, or our own trial font (fonts/cubarium-dots.ttf, built by scripts/install-dot-font.sh; greyed while that file is missing). After a rebuild, pick Gridlite and Ours again to see the new glyphs. Stored in [view] dot_font."},
		{"section": "Dev", "group": "World", "name": "Full weather", "type": "toggle", "mode": "live",
			"get": func(): return shell.top_bar.full_weather if shell != null and shell.get("top_bar") != null else null,
			"set": func(v): shell.top_bar.set_full_weather(v),
			"enabled": func(): return shell != null and shell.get("top_bar") != null,
			"tip": "The top bar shows the simulation's whole season and weather (the wet or dry season and how far into it, the year and its day, rain, air and sky) in place of what the colony knows (today: nothing). This run only."},
		{"section": "Dev", "group": "Water and edges", "name": "Falling water", "type": "options", "mode": "live",
			"options": [["sheet", "Sheet"], ["flat", "Flat"], ["noedges", "No edges"], ["smooth", "Smooth"]],
			"get": func(): return view.free_stream if view != null and "free_stream" in view else null,
			"set": func(v): view.set_free_stream(v),
			"enabled": func(): return view != null and view.has_method("set_free_stream"),
			"tip": "The free camera's falling water (B toggles Sheet and Flat). This run only."},
		{"section": "Dev", "group": "Water and edges", "name": "Water look", "type": "options", "mode": "live",
			"options": [["weather", "Weather"], ["today", "Today"], ["calm", "Calm"], ["lake", "Lake"], ["lively", "Lively"]],
			"get": func(): return dev_values.get("Water look"),
			"set": func(v): _renderer_call("Water look", "free_set_water", v),
			"enabled": func(): return _renderer_has("free_set_water"),
			"tip": "The free camera's water. Blank until chosen: the renderer has no getter. This run only."},
		{"section": "Dev", "group": "Water and edges", "name": "Edges", "type": "options", "mode": "live",
			"options": [["fixed", "Fixed"], ["facing", "Facing"], ["off", "Off"]],
			"get": func(): return dev_values.get("Edges"),
			"set": func(v): _renderer_call("Edges", "free_set_edges", v),
			"enabled": func(): return _renderer_has("free_set_edges"),
			"tip": "The render core's edge rules. Blank until chosen: the renderer has no getter. This run only."},
		{"section": "Dev", "group": "Engine", "name": "Surface", "type": "options", "mode": "live",
			"options": [["mesh", "Mesh 4x"], ["mesh8", "Mesh 8x"], ["ray", "Ray"]],
			"get": func(): return dev_values.get("Surface"),
			"set": func(v): _renderer_call("Surface", "free_set_primary", v),
			"enabled": func(): return _renderer_has("free_set_primary"),
			"tip": "What finds each pixel's surface: chunk meshes at 4x or 8x MSAA, or the ray core. Blank until chosen. This run only."},
		{"section": "Dev", "group": "Engine", "name": "Readback", "type": "options", "mode": "live",
			"options": [[false, "Async"], [true, "Sync"]],
			"get": func(): return dev_values.get("Readback"),
			"set": func(v): _renderer_call("Readback", "free_set_sync", v),
			"enabled": func(): return _renderer_has("free_set_sync"),
			"tip": "The free camera's frames read back through the ring (Async) or at once (Sync). Blank until chosen. This run only."},
		{"section": "Dev", "group": "Engine", "name": "Building models", "type": "toggle", "mode": "live",
			"get": func(): return _renderer().buildings_enabled() if _renderer_has("buildings_enabled") else null,
			"set": func(v): _renderer().set_buildings_enabled(v),
			"enabled": func(): return _renderer_has("set_buildings_enabled"),
			"tip": "The colony's buildings drawn as models. This run only."},
		{"section": "Dev", "group": "Engine", "name": "Ray queries", "type": "toggle", "mode": "restart",
			"get": func(): return bool(shell.settings.get_value("view", "ray_queries", true)),
			"set": func(v): _store_view("ray_queries", v, "set_ray_queries"),
			"tip": "The sun traced in hardware where the GPU can (the same picture). Off is live; on needs the app started with it on. Stored in [view] ray_queries."},
		{"section": "Dev", "group": "Engine", "name": "GPU frame handoff", "type": "toggle", "mode": "restart",
			"get": func(): return bool(shell.settings.get_value("view", "frame_handoff", true)),
			"set": func(v): _store_view("frame_handoff", v, "set_frame_handoff"),
			"tip": "Frames handed to the view on the GPU (off: the CPU path). Read when the renderer starts: load a world or restart. Stored in [view] frame_handoff."},
		{"section": "Dev", "group": "Engine", "name": "HDR output", "type": "toggle", "mode": "live",
			"get": func(): return shell.current_hdr_output() if shell != null and shell.has_method("current_hdr_output") else false,
			"set": func(v): shell._on_hdr_output_changed(v),
			"enabled": func(): return shell != null and shell.has_method("_on_hdr_output_changed"),
			"tip": "Linear RGBA16F HDR display output on Wayland (Godot use_hdr_2d + hdr_output_requested). Off by default; SDR stays unchanged when off. This run only (persistent via [view] hdr_output or [light] hdr_output)."},
		{"section": "Dev", "group": "Engine", "name": "HDR paper white", "type": "slider", "mode": "live",
			"range": [80.0, 400.0, 10.0],
			"get": func(): return shell.current_hdr_paper_white() if shell != null and shell.has_method("current_hdr_paper_white") else 200.0,
			"set": func(v): shell._on_hdr_paper_white_changed(v),
			"enabled": func(): return shell != null and shell.has_method("_on_hdr_paper_white_changed"),
			"tip": "SDR reference white (paper white) luminance in nits for the HDR tone step. This run only."},
		{"section": "Dev", "group": "Engine", "name": "HDR peak nits", "type": "slider", "mode": "live",
			"range": [200.0, 4000.0, 50.0],
			"get": func(): return shell.current_hdr_peak_nits() if shell != null and shell.has_method("current_hdr_peak_nits") else 1000.0,
			"set": func(v): shell._on_hdr_peak_nits_changed(v),
			"enabled": func(): return shell != null and shell.has_method("_on_hdr_peak_nits_changed"),
			"tip": "Peak display luminance in nits for the HDR tone step (headroom = peak / paper white). This run only."},
		{"section": "Dev", "group": "Engine", "name": "Frame cap", "type": "stops", "mode": "live",
			"options": [[30.0, "30 /s"], [60.0, "60 /s"], [120.0, "120 /s"], [1000.0, "No cap"]],
			"get": func(): return _renderer().frame_cap() if _renderer_has("frame_cap") and _renderer().frame_cap() > 0.0 else null,
			"set": func(v): _renderer().set_frame_cap(v),
			"enabled": func(): return _renderer_has("set_frame_cap"),
			"tip": "The most pictures a second the renderer draws (the app starts it at 60). This run only."},

		_option_row("Rock", "Rock look", "render.rock_look", "options", "live", {"options": [
			["cap-grain", "Cap grain"], ["today", "Today"], ["lift", "Lift"], ["lift-more", "Lift more"],
			["pale-cap", "Pale cap"], ["slate", "Slate"], ["rose", "Rose"], ["grain", "Grain"], ["strata", "Strata"]]},
			"How bare rock is drawn ([render] rock_look)."),
		_option_row("Rock", "Rock strata", "render.rock_strata", "options", "live", {"options": [
			["none", "None"], ["seams", "Seams"], ["bands", "Bands"], ["veins", "Veins"]]},
			"Fine beds on rock's sides, with any look ([render] rock_strata)."),
		_option_row("Rock", "Cap", "render.rock.cap", "slider", "live", {"range": [0.0, 1.0, 0.05]},
			"Cap grain: how far bare rock tops go toward the pale cap ([render.rock] cap)."),
		_option_row("Rock", "Grain", "render.rock.grain", "slider", "live", {"range": [0.0, 1.0, 0.02]},
			"Cap grain: each rock voxel's tone within this share ([render.rock] grain)."),
		_option_row("Rock", "Flecks", "render.rock.flecks", "slider", "live", {"range": [0.0, 1.0, 0.025]},
			"Cap grain: the share of rock voxels drawn as a pale fleck ([render.rock] flecks)."),
		_option_row("Rock", "Strata strength", "render.rock.strata", "slider", "live", {"range": [0.0, 1.0, 0.05]},
			"How strong the strata on rock's sides are ([render.rock] strata)."),

		_option_row("Meadow wind", "Calm", "render.meadow.strength_calm", "slider", "live", {"range": [0.0, 4.0, 0.1]},
			"Grass wind strength in calm weather ([render.meadow] strength_calm)."),
		_option_row("Meadow wind", "Breezy", "render.meadow.strength_breezy", "slider", "live", {"range": [0.0, 4.0, 0.1]},
			"Grass wind strength at the breezy anchor ([render.meadow] strength_breezy)."),
		_option_row("Meadow wind", "Lively", "render.meadow.strength_lively", "slider", "live", {"range": [0.0, 4.0, 0.1]},
			"Grass wind strength in the liveliest weather ([render.meadow] strength_lively)."),
		_option_row("Meadow wind", "Sheen", "render.meadow.sheen", "slider", "live", {"range": [0.0, 2.0, 0.1]},
			"A bent blade's light sheen per unit of its lean; 0 off ([render.meadow] sheen)."),
		_option_row("Meadow wind", "Cover looks", "render.meadow.cover_looks", "toggle", "restart", {},
			"Springturf, velvetpad and stonecushion drawn with the grass and moss looks ([render.meadow] cover_looks). The next world loaded."),

		_option_row("Haze and horizon", "Torus haze", "light.torus_haze_enabled", "toggle", "live", {},
			"The distance haze on a wrapping world ([light] torus_haze_enabled)."),
		_option_row("Haze and horizon", "Haze starts", "light.torus_haze_start_worlds", "slider", "live", {"range": [0.0, 4.0, 0.25]},
			"Clear this many map widths from the eye before the haze ([light] torus_haze_start_worlds)."),
		_option_row("Haze and horizon", "Horizon", "light.horizon", "options", "live", {"options": [
			["today", "Today"], ["haze", "Haze"], ["curve", "Curve"], ["curve-deep", "Curve deep"], ["curve-haze", "Curve haze"]]},
			"How a wrapping world's land ends at the draw distance ([light] horizon)."),
		_option_row("Haze and horizon", "Draw distance", "light.horizon_distance_m", "slider", "live", {"range": [32.0, 256.0, 8.0]},
			"How far you see before the haze is full, metres ([light] horizon_distance_m)."),

		_option_row("Plants", "Drape cords", "drape.cords", "toggle", "restart", {},
			"The vaulttree's drapes as thin cords ([drape] cords). The next world loaded."),

		_option_row("Colonists", "Colonist bodies", "render.fine.colonist_bodies", "toggle", "restart", {},
			"Colonists drawn as the two base bodies (the man's and the woman's, in undergarments, walking and standing) in place of their figure ([render.fine] colonist_bodies). Needs Fine models on. The next world loaded."),

		_option_row("Drone", "Sensor: nearby animals", "sensor.nearby", "toggle", "live", {},
			"The drone's sensor also shows every animal within 20 m that plants hide, not only the one picked on the drone's screen ([sensor] nearby). From the next picture."),
		_option_row("Drone", "Sensor colours", "sensor.palette", "options", "live", {"options": [
			["cyber", "Cyber"], ["player", "Your colour"]]},
			"The drone sensor's patch in the cyber look's colours, or in tones of the drone screen's one colour ([sensor] palette, player_colour). From the next picture."),
		_option_row("Drone", "Sensor: through ground", "sensor.through_ground", "toggle", "live", {},
			"The drone's sensor also shows the picked animal where rock or ground hides it, not only plants; never under a roof of rock ([sensor] through_ground). From the next picture."),
	]


## DEV-ROWS: a Dev row on the renderer's presentation option `key` (its config path).
func _option_row(group: String, name: String, key: String, type: String, mode: String, extra: Dictionary, tip: String) -> Dictionary:
	var row := {"section": "Dev", "group": group, "name": name, "type": type, "mode": mode, "key": key,
		"get": func(): return _option_get(name, key),
		"set": func(v): _option_set(name, key, v),
		"enabled": func(): return _renderer_has("set_render_option"),
		"tip": tip + " This run only."}
	row.merge(extra)
	return row


## The option's value in force (the renderer's), or the last set here when it cannot say.
func _option_get(name: String, key: String):
	if _renderer_has("render_option"):
		var v = _renderer().render_option(key)
		if v != null:
			return v
	return dev_values.get(name)


func _option_set(name: String, key: String, value) -> void:
	if not _renderer_has("set_render_option"):
		return
	var why: String = _renderer().set_render_option(key, value)
	if why != "":
		push_warning("dev panel: %s: %s" % [name, why])
		return
	dev_values[name] = value


static func _zip(values: Array, words: Array) -> Array:
	var out := []
	for i in values.size():
		out.append([values[i], words[i]])
	return out


func _renderer():
	if shell == null or shell.world_view == null or not "renderer" in shell.world_view:
		return null
	return shell.world_view.renderer


func _renderer_has(method: String) -> bool:
	var r = _renderer()
	return r != null and r.has_method(method)


## A Dev row's renderer setter with no getter: call it and keep the value (this run only).
func _renderer_call(name: String, method: String, value) -> void:
	if not _renderer_has(method):
		return
	var why = _renderer().call(method, value)
	if why is String and why != "":
		push_warning("dev panel: %s: %s" % [name, why])
		return
	dev_values[name] = value


## A Dev row whose switch the shell's settings file already holds and reads at start.
func _store_view(key: String, value, view_method: String) -> void:
	shell.settings.set_value("view", key, value)
	shell.settings.save(shell.settings_path)
	if shell.world_view != null and shell.world_view.has_method(view_method):
		shell.world_view.call(view_method, value)


## DOT-FONT: the dot font in force, stored for the next start ([view] dot_font, read by main.gd).
func _store_dot_font(which: String) -> void:
	shell.settings.set_value("view", "dot_font", DotFont.use(which))
	shell.settings.save(shell.settings_path)


func _build_list() -> void:
	var pins = shell.settings.get_value("dev_panel", "pins", DEFAULT_PINS)
	var unfolded = shell.settings.get_value("dev_panel", "unfolded", [])
	var title := Label.new()
	title.text = "Pinned"
	_list.add_child(title)
	_pinned = VBoxContainer.new()
	_list.add_child(_pinned)
	_pin_hint = Label.new()
	_pin_hint.theme_type_variation = &"Small"
	_pin_hint.modulate.a = 0.65
	_pin_hint.text = "Pin a row to keep it here."
	_list.add_child(_pin_hint)
	var section := ""
	for row in rows:
		var group: String = row.get("group", row["section"])
		if row["section"] != section:
			section = row["section"]
			if section != group:
				var heading := Label.new()
				heading.text = section
				_list.add_child(heading)
		if not _groups.has(group):
			_add_group(group, group in unfolded)
		_add_row(row, group, row["name"] in pins)
	_update_groups()


func _add_group(group: String, unfolded: bool) -> void:
	var header := Button.new()
	header.focus_mode = Control.FOCUS_NONE
	header.flat = true
	header.toggle_mode = true
	header.button_pressed = unfolded
	header.alignment = HORIZONTAL_ALIGNMENT_LEFT
	_list.add_child(header)
	# The whole header is one click target, including the name and count.
	var labels := HBoxContainer.new()
	header.add_child(labels)
	labels.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	labels.offset_left = 30
	labels.mouse_filter = Control.MOUSE_FILTER_IGNORE
	var title := Label.new()
	title.text = group
	labels.add_child(title)
	var count := Label.new()
	count.theme_type_variation = &"Small"
	labels.add_child(count)
	var body := VBoxContainer.new()
	_list.add_child(body)
	_groups[group] = {"header": header, "count": count, "body": body}
	header.toggled.connect(_layout_changed.unbind(1))


func _update_groups() -> void:
	_pinned.visible = _pinned.get_child_count() > 0
	_pin_hint.visible = not _pinned.visible
	for g in _groups.values():
		var unfolded: bool = g.header.button_pressed
		g.header.text = "▾" if unfolded else "▸"
		g.count.text = "" if unfolded else "(%d)" % g.body.get_child_count()
		g.body.visible = unfolded and g.body.get_child_count() > 0
		# A group whose rows are all pinned has nothing left to fold: no header.
		g.header.visible = g.body.get_child_count() > 0


func _layout_changed() -> void:
	_update_groups()
	var pins := _controls.keys().filter(func(n): return _controls[n].pin.button_pressed)
	var unfolded := _groups.keys().filter(func(g): return _groups[g].header.button_pressed)
	shell.settings.set_value("dev_panel", "pins", pins)
	shell.settings.set_value("dev_panel", "unfolded", unfolded)
	shell.settings.save(shell.settings_path)


func _toggle_pin(name: String, group: String) -> void:
	var c: Dictionary = _controls[name]
	var target: VBoxContainer = _pinned if c.pin.button_pressed else _groups[group].body
	# Count only the earlier declared rows already in the destination.
	var index := 0
	for row in rows:
		if row["name"] == name:
			break
		if _controls[row["name"]].line.get_parent() == target:
			index += 1
	c.line.reparent(target, false)
	target.move_child(c.line, index)
	_pin_words(c.pin, name)
	_layout_changed()


func _pin_words(pin: Button, name: String) -> void:
	pin.text = "★" if pin.button_pressed else "☆"
	pin.tooltip_text = ("Unpin " if pin.button_pressed else "Pin ") + name


func _add_row(row: Dictionary, group: String, pinned: bool) -> void:
	var line := HBoxContainer.new()
	var body: VBoxContainer = _pinned if pinned else _groups[group].body
	body.add_child(line)
	var pin := Button.new()
	pin.focus_mode = Control.FOCUS_NONE
	pin.flat = true
	pin.toggle_mode = true
	pin.button_pressed = pinned
	_pin_words(pin, row["name"])
	pin.pressed.connect(_toggle_pin.bind(row["name"], group))
	line.add_child(pin)
	var label := Label.new()
	label.theme_type_variation = &"Small"
	label.text = row["name"]
	label.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	label.clip_text = true
	if row.get("tip", "") != "":
		label.tooltip_text = row["tip"]
		label.mouse_filter = Control.MOUSE_FILTER_PASS
	line.add_child(label)
	if row["mode"] == "restart":
		var mark := Label.new()
		mark.theme_type_variation = &"Warn"
		mark.text = "restart"
		mark.tooltip_text = row.get("tip", "")
		mark.mouse_filter = Control.MOUSE_FILTER_PASS
		line.add_child(mark)
	var control: Control
	var words: Label = null
	match row["type"]:
		"toggle":
			var box := CheckButton.new()
			box.toggled.connect(func(on: bool): _apply(row, on))
			control = box
		"stops", "slider":
			var slider := HSlider.new()
			if row["type"] == "stops":
				slider.min_value = 0
				slider.max_value = row["options"].size() - 1
				slider.step = 1
				slider.tick_count = row["options"].size()
				slider.ticks_on_borders = true
				slider.value_changed.connect(func(v: float): _apply(row, row["options"][int(v)][0]))
			else:
				var r: Array = row["range"]
				slider.min_value = r[0]
				slider.max_value = r[1]
				slider.step = r[2]
				slider.value_changed.connect(func(v: float): _apply(row, v))
			slider.scrollable = false
			slider.custom_minimum_size.x = 64
			slider.size_flags_vertical = Control.SIZE_SHRINK_CENTER
			control = slider
			words = Label.new()
			words.theme_type_variation = &"Small"
			# Leave room for the pin and the row name when the scrollbar is visible.
			words.custom_minimum_size.x = 56
		"options":
			var pick := OptionButton.new()
			for o in row["options"]:
				pick.add_item(o[1])
			pick.custom_minimum_size.x = 120
			pick.item_selected.connect(func(i: int): _apply(row, row["options"][i][0]))
			control = pick
	control.focus_mode = Control.FOCUS_NONE
	line.add_child(control)
	if words != null:
		line.add_child(words)
	_controls[row["name"]] = {"row": row, "control": control, "words": words, "line": line, "pin": pin}


## A row changed here: apply it through the row's setter, show what is in force now.
func _apply(row: Dictionary, value) -> void:
	if _updating:
		return
	row["set"].call(value)
	refresh()
	var page = shell.settings_page if shell != null else null
	if page != null and page.is_visible_in_tree() and page.has_method("sync_from_shell"):
		page.sync_from_shell()


func _refresh_if_open() -> void:
	if visible:
		refresh()


## Show every row's value in force, without applying anything.
func refresh() -> void:
	_updating = true
	for name in _controls:
		var c: Dictionary = _controls[name]
		var row: Dictionary = c["row"]
		var value = row["get"].call()
		var on: bool = row["enabled"].call() if row.has("enabled") else true
		var control: Control = c["control"]
		match row["type"]:
			"toggle":
				(control as CheckButton).set_pressed_no_signal(value == true)
				(control as CheckButton).disabled = not on or value == null
			"stops":
				var i := _index_of(row["options"], value)
				(control as HSlider).set_value_no_signal(maxi(i, 0))
				(control as HSlider).editable = on
				c["words"].text = row["options"][i][1] if i >= 0 else "?"
			"slider":
				if value != null:
					(control as HSlider).set_value_no_signal(float(value))
				(control as HSlider).editable = on
				c["words"].text = "?" if value == null else str(snappedf(float(value), (control as HSlider).step))
			"options":
				(control as OptionButton).select(_index_of(row["options"], value))
				(control as OptionButton).disabled = not on
		c["line"].modulate.a = 1.0 if on else 0.5
	_updating = false


## The option whose value is `value` (the nearest, for numbers); -1 when none or null.
static func _index_of(options: Array, value) -> int:
	if value == null:
		return -1
	var nearest := -1
	for i in options.size():
		var o = options[i][0]
		if typeof(o) == typeof(value) and o == value:
			return i
		if typeof(o) in [TYPE_INT, TYPE_FLOAT] and typeof(value) in [TYPE_INT, TYPE_FLOAT]:
			if nearest < 0 or absf(float(o) - float(value)) < absf(float(options[nearest][0]) - float(value)):
				nearest = i
	return nearest


func toggle() -> void:
	if visible:
		close()
	else:
		open()


func open() -> void:
	refresh()
	_stats_prev = {}
	_shown_prev = -1
	_readout_left = 0.0
	_update_readout()
	_sim_prev = {}
	_sim_left = 0.0
	_update_sim()
	visible = true
	_fit()
	# Sizes settle once the rows are laid out in the tree.
	_fit.call_deferred()


func close() -> void:
	visible = false


func set_dock(side: String) -> void:
	dock = "left" if side == "left" else "right"
	_dock_button.text = _dock_words()
	_fit()


func _dock_words() -> String:
	return "Dock left" if dock == "right" else "Dock right"


## The row's control (tests read and drive it).
func control_of(name: String) -> Control:
	return _controls[name]["control"] if _controls.has(name) else null


## Change row `name` to `value` as a pointer would: through the control's own signal.
func choose(name: String, value) -> void:
	var c: Dictionary = _controls[name]
	var row: Dictionary = c["row"]
	var control: Control = c["control"]
	match row["type"]:
		"toggle":
			(control as CheckButton).button_pressed = bool(value)
		"stops":
			(control as HSlider).value = _index_of(row["options"], value)
		"slider":
			(control as HSlider).value = float(value)
		"options":
			var i := _index_of(row["options"], value)
			(control as OptionButton).select(i)
			(control as OptionButton).item_selected.emit(i)


## The value row `name` shows (null when it shows none).
func shown(name: String):
	var c: Dictionary = _controls[name]
	var row: Dictionary = c["row"]
	var control: Control = c["control"]
	match row["type"]:
		"toggle":
			return (control as CheckButton).button_pressed
		"stops":
			return row["options"][int((control as HSlider).value)][0]
		"slider":
			return (control as HSlider).value
		"options":
			var i := (control as OptionButton).selected
			return row["options"][i][0] if i >= 0 else null
	return null


func _fit() -> void:
	var parent := get_parent() as Control
	if parent == null or not visible:
		return
	var room := maxf(120.0, parent.size.y - 2.0 * EDGE)
	var list_h := _list.get_combined_minimum_size().y
	# What the strip needs beside the list, summed from its parts (DEV-ROWS: the strip's own
	# combined minimum is cached and can still hold the list's old height here).
	var box := _scroll.get_parent() as VBoxContainer
	var sep := float(box.get_theme_constant(&"separation"))
	var rest := 0.0
	for c in box.get_children():
		if c != _scroll and c is Control and (c as Control).visible:
			rest += (c as Control).get_combined_minimum_size().y + sep
	var style := get_theme_stylebox(&"panel")
	if style != null:
		rest += style.get_minimum_size().y
	var list_room := clampf(list_h, 0.0, maxf(0.0, room - rest))
	_scroll.custom_minimum_size = Vector2(0, list_room)
	size = Vector2(WIDTH, 0)
	size = Vector2(WIDTH, minf(room, rest + list_room))
	position = Vector2(parent.size.x - WIDTH - EDGE if dock == "right" else EDGE, EDGE)


func _process(delta: float) -> void:
	if not visible:
		return
	_sim_left -= delta
	if _sim_left <= 0.0:
		_sim_left = SIM_S
		var sim_lines := _sim.get_line_count()
		_update_sim()
		if _sim.get_line_count() != sim_lines:
			_fit()
	_readout_left -= delta
	if _readout_left > 0.0:
		return
	_readout_left = READOUT_S
	var lines := _readout.get_line_count()
	_update_readout()
	refresh()
	# The readout grows from one line to three once measured: the list gives it the room
	# (a long list would otherwise push the strip past the screen's foot).
	if _readout.get_line_count() != lines:
		_fit()


## Pictures a second and the time per picture, from the renderer's own counts.
func _update_readout() -> void:
	var loop := Engine.get_frames_per_second()
	var r = _renderer()
	if r == null or not r.has_method("stats"):
		_readout.text = "No world drawn.  Godot loop %d fps" % loop
		return
	var s: Dictionary = r.stats()
	var now := Time.get_ticks_msec()
	var prev := _stats_prev
	_stats_prev = s
	var shown: int = shell.world_view.frames_shown if "frames_shown" in shell.world_view else 0
	var shown_prev := _shown_prev
	_shown_prev = shown
	var seconds := (now - _stats_at) / 1000.0
	_stats_at = now
	var d := func(k: String) -> float: return float(s.get(k, 0.0)) - float(prev.get(k, 0.0))
	# A new renderer starts its counts again: no line until the next one.
	if prev.is_empty() or seconds <= 0.0 or d.call("free_frames") < 0.0 or shown_prev < 0 or shown < shown_prev:
		_readout.text = "Measuring…  Godot loop %d fps" % loop
		return
	var pictures: float = d.call("free_frames") / seconds
	var text := "%.1f pictures/s  %s" % [pictures, ("%.1f ms each" % (1000.0 / pictures)) if pictures > 0.0 else "none new"]
	text += "\nGPU %s" % [("%.2f ms a picture" % (d.call("free_gpu_ms") / d.call("free_frames"))) if pictures > 0.0 else "idle"]
	text += "\nShown %.1f/s  Godot loop %d fps" % [(shown - shown_prev) / seconds, loop]
	_readout.text = text


## TOP-BAR: the simulation's ticks a second, the rate asked for, and its milliseconds a tick
## (the mean and the slowest) over the last SIM_S, from the session's `tick_costs()`.
func _update_sim() -> void:
	var session = shell.session if shell != null else null
	if session == null or not session.has_method("tick_costs"):
		_sim.text = "Sim: no tick costs"
		return
	var st = session.status()
	st = st if st is Dictionary else {}
	if not bool(st.get("running", false)):
		_sim.text = "Sim: no world"
		_sim_prev = {}
		return
	var costs: Dictionary = session.tick_costs()
	var now := Time.get_ticks_msec()
	var prev := _sim_prev
	_sim_prev = costs
	var seconds := (now - _sim_at) / 1000.0
	_sim_at = now
	var held := bool(st.get("paused", false)) or bool(st.get("view_held", false))
	var target := 0.0 if held else float(st.get("speed", 1.0)) * TICK_HZ
	var asked := ("paused" if bool(st.get("paused", false)) else "held") if held else "target %.0f at %s×" % [target, TopBarScript._num(float(st.get("speed", 1.0)))]
	var ticks := float(costs.get("stepped", 0)) - float(prev.get("stepped", 0))
	if prev.is_empty() or seconds <= 0.0 or ticks < 0.0:
		_sim.text = "Sim measuring…  (%s)" % asked
		return
	var line := "Sim %.1f ticks/s  (%s)" % [ticks / seconds, asked]
	if ticks > 0.0:
		var mean := (float(costs.get("step_ns", 0)) - float(prev.get("step_ns", 0))) / ticks / 1e6
		line += "\nTick %.2f ms mean, %.2f ms worst" % [mean, float(costs.get("worst_ms", 0.0))]
	else:
		line += "\nTick: none stepped"
	_sim.text = line


## TOP-BAR: the simulation readout's text (tests read it).
func sim_text() -> String:
	return _sim.text if _sim != null else ""
