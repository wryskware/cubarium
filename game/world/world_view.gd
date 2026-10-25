class_name WorldView
extends Control
## **The world, drawn by the Rust renderer** (H1 of design/handoffs/hybrid-renderer-2026-10-07.md,
## D-0005): `cubarium-gpu`'s voxel walk, its lighting and sky, at the pixel-scale raster,
## shown full-size under the UI with the desktop window's fit and nearest upscale. The
## renderer runs on the session's loop and a presenter thread of its own
## (`WorldRenderer`); this node takes its newest frame each `_process`.
##
## API (the shell's contract, design/handoffs/godot-direction-2026-10-07.md):
## - `attach(session)` draws a live `CubariumSession` (the renderer hooks into its loop);
##   `detach()` stops (the last frame stays).
## - `show_view(view)` draws a candidate: `view` is `candidate_ref(i)` (or `candidate_view(i)`),
##   which names its session and index (`source`, `candidate`); the candidate's own world is
##   rendered. With input off (a thumbnail), up to two stage together, each until its first
##   picture is up. That picture is the fast tier (open sky, no shading bake); with
##   `still_lighting` "refined" (the default) the exact sky shading follows and eases in,
##   with "fast" the first picture is the last. A thumbnail's renderer is freed once its
##   frame is `settled` (nothing more is coming).
## - `input_enabled`: false ignores pointer and pan input (a menu is open).
## - `reset_framing()`: the whole strip in view, the ring unturned.
## - Signals `animal_hovered(id)` (−1 for none) and `animal_clicked(id)` (−1 for empty
##   ground). A press and release under 5 px of movement is a click; more is a drag.
## - `set_highlight(id)`: the renderer draws that animal's cells leaning toward white (−1
##   clears). `follow(id)` keeps it in view, easing; `stop_follow()`. Panning by hand stops
##   following.
## - `set_animal_motion(movement, subpixel, startup := false)`: how the renderer draws
##   animals, live: `movement` "smooth" or "stepped", `subpixel` (smooth only). `startup`
##   marks a viewer's stored settings, under what the environment named at startup
##   (`CUBARIUM_ANIMALS`, `CUBARIUM_ANIMAL_SUBPIXEL`); a change while it runs applies whole.
##   Kept and applied when the renderer starts if it has not yet. `animal_motion()` is the
##   renderer's view of them (`WorldRenderer.animal_motion`), {} before it starts.
## - `set_particle_level(level)`: the Settings tab's particle effects, "off", "low",
##   "medium" or "high", over the config's `[particles]`; kept and applied when the renderer
##   starts if it has not yet. `particle_level()` is the level in force ("" before it starts
##   with none asked).
## - `capture(size) -> Image`: the latest frame as framed, fitted into `size`.
## - `problem() -> String`: why nothing is drawn yet, when the renderer did not start or
##   gave up ("" otherwise), so a thumbnail can say so instead of staying blank.
##
## Mouse wheel zooms toward the pointer (1–4×); Home restores the overview. Drag,
## arrows/WASD and the left stick pan in both axes. The camera lives in baseline raster
## coordinates: Rust renders integer detail tiers and cropped frames, while Godot smooths
## the fractional camera movement and zoom without changing the world projection.
##
## **Free camera** (RC-GODOT, roadmap §8 Q9; the keys and speeds are a study choice, the
## UI is Wrysk's): V toggles it (`set_free_camera`); today's view stays the default. The
## Rust renderer draws the world through its render core from a camera it eases toward the
## one asked: right or middle drag orbits (turn and tilt), the wheel zooms toward the
## focus, Alt+wheel steps the max visible level, WASD/arrows, the left stick and the
## screen's edge pan, Q/E turn, left drag pans with the ground under the cursor, Home
## frames it from today's view again. A click picks what the core's surface output names
## under the cursor: `animal_clicked(id)`, and `cell_clicked(cell)` for the voxel.
##
## **A tool** (ORDERS-UI-SHELL): `tool` (the colony HUD, ui/colony/colony_hud.gd) sees pointer
## events and keys first, through `tool_input(event) -> bool` and `tool_key(event) -> bool`;
## what it uses the view leaves alone (an armed brush takes the left button; Shift + wheel
## sizes it). For it: `free_pick()`, `world_screen(voxels)`, `set_focus(voxels)`, `free_focus()`.

signal animal_hovered(id: int)
signal animal_clicked(id: int)
## Free camera only: the voxel under a click (−1s for sky).
signal cell_clicked(cell: Vector3i)

## The presentation config (lighting tier, `[light]`, haze, `px_per_voxel`), relative to the
## repository root.
const DEFAULT_CONFIG := "config/desktop/terrarium.toml"
const FPS := 60.0
const SCOPE := preload("res://ui/neon/zoom_scope.gdshader")
const ZOOM_MIN := 1.0
const ZOOM_MAX := 4.0
const ZOOM_WHEEL_STEP := 1.16
const ZOOM_EASE_S := 0.10
const PAN_EASE_S := 0.12
const DRAG_EASE_S := 0.05
const FOLLOW_EASE_S := 0.35
## Key and stick pan speed: view widths per second.
const PAN_SPEED := 0.5
const STICK_DEADZONE := 0.2
## A press that moves less than this many pixels before release is a click.
const CLICK_SLOP_PX := 5.0
## The smallest pick box round an animal, screen pixels.
const PICK_MIN_PX := 10.0
## The free camera's controls (study choices): the toggle, degrees a dragged pixel turns
## and tilts, degrees a second Q/E turns, and the screen edge that pans, pixels.
const FREE_KEY := KEY_V
## Study choice (APP-FRAME, Wrysk 2026-10-20): the free camera's falling water is RC-STREAM's
## soft sheet ("sheet", C) by default; this key toggles RC-WATER's flat rule ("flat") and back.
const STREAM_KEY := KEY_B
const FREE_STREAM_DEFAULT := "sheet"
const FREE_TURN_PER_PX := 0.25
const FREE_TILT_PER_PX := 0.2
const FREE_TURN_PER_S := 90.0
const FREE_EDGE_PX := 6.0
## A plain map-editor overview, steered through the normal free-camera controls.
const MAP_YAW := 45.0
const MAP_PITCH := 45.0

## Area-average in linear light for fractional fits; nearest at whole pixel scales.
## All samples use the same baseline camera transform as picking, follow and captures.
const SHADER := """
shader_type canvas_item;
render_mode blend_disabled;
uniform vec2 view_size = vec2(1.0);
uniform vec2 raster_size = vec2(1.0);
uniform vec2 world_size = vec2(1.0);
uniform vec2 camera_center = vec2(0.5);
uniform vec2 source_center = vec2(0.5);
uniform float step_px = 1.0;
uniform bool wrap_frame = true;
const int MAX_TAPS = 8;
vec3 dec(vec3 c) { return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(vec3(0.04045), c)); }
vec3 enc(vec3 c) {
	c = max(c, vec3(0.0));
	return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(vec3(0.0031308), c));
}
void fragment() {
	vec2 panel = floor(UV * view_size);
	vec2 delta = (panel + 0.5 - view_size * 0.5) * step_px;
	vec2 world = camera_center + delta;
	vec2 centre = source_center + delta;
	vec2 lo = centre - 0.5 * step_px;
	vec2 hi = centre + 0.5 * step_px;
	if (abs(delta.x) - 0.5 * step_px >= world_size.x * 0.5 || world.y + 0.5 * step_px <= 0.0 || world.y - 0.5 * step_px >= world_size.y
		|| hi.y <= 0.0 || lo.y >= raster_size.y || (!wrap_frame && (hi.x <= 0.0 || lo.x >= raster_size.x))) {
		COLOR = vec4(0.0, 0.0, 0.0, 1.0);
	} else {
		vec2 over = max(hi - lo - float(MAX_TAPS - 1), vec2(0.0));
		lo += 0.5 * over;
		hi -= 0.5 * over;
		lo.y = max(lo.y, 0.0);
		hi.y = min(hi.y, raster_size.y);
		if (!wrap_frame) { lo.x = max(lo.x, 0.0); hi.x = min(hi.x, raster_size.x); }
		int rw = int(wrap_frame ? world_size.x : raster_size.x);
		int x0 = int(floor(lo.x));
		int x1 = int(ceil(hi.x)) - 1;
		int y0 = int(floor(lo.y));
		int y1 = min(int(ceil(hi.y)) - 1, int(raster_size.y) - 1);
		vec3 sum = vec3(0.0);
		float total = 0.0;
		for (int y = y0; y <= y1 && y < y0 + MAX_TAPS; y++) {
			float wy = min(hi.y, float(y + 1)) - max(lo.y, float(y));
			if (wy <= 1e-4) { continue; }
			for (int x = x0; x <= x1 && x < x0 + MAX_TAPS; x++) {
				float wx = min(hi.x, float(x + 1)) - max(lo.x, float(x));
				if (wx <= 1e-4) { continue; }
				int xr = ((x % rw) + rw) % rw;
				sum += wx * wy * dec(texelFetch(TEXTURE, ivec2(xr, y), 0).rgb);
				total += wx * wy;
			}
		}
		COLOR = total <= 1e-4 ? vec4(0.0, 0.0, 0.0, 1.0) : vec4(enc(sum / total), 1.0);
	}
}
"""

## When false, pointer and pan input are ignored (the shell turns it off under a menu).
var input_enabled := true:
	set(v):
		input_enabled = v
		if not v:
			_dragging = false
			_set_hovered(-1)

## A presentation config to use instead of the desktop terrarium's (an absolute path, or
## relative to the repository root). Set before `attach` or `show_view`.
var config_path := ""

var session = null
var renderer = null
## The colony HUD while colony mode is on (see the header), else null.
var tool = null
## The free camera is asked for (it draws once the renderer's free frames arrive), and the
## latest frame shown is one of its frames.
var free_camera := false
var frame_free := false
var _orbiting := false
## The animals' live settings asked for, [movement, subpixel, startup]; [] for the config's.
var motion := []
var highlighted := -1
var following := -1
var hovered := -1
## The latest frame: its raster, its turn round the ring, its world, its tick.
var raster_size := Vector2i.ZERO
## Full overview dimensions, unchanged by detail tiers and camera crops.
var baseline_size := Vector2i.ZERO
var frame_view_x := 0
var frame_view_y := 0
var frame_factor := 1.0
var frame_s := 1
var frame_base_s := 1
var scope_enabled := true
## The particle level asked for (`set_particle_level`); "" for the config's.
var particles := ""
var frame_generation := -1
var frame_tick := -1
var frames_shown := 0
var lighting_ready := false
## The last frame is a still world's last picture: lit and eased in, the fast tier alone, or
## the wait for its lighting given up.
var settled := false
## How a candidate shown here is lit: "refined" or "fast" (a renderer option a lighting
## setting can switch; read when the view starts drawing).
var still_lighting := "refined"
## Milliseconds spent turning frames into the texture (create + upload), cumulative.
var upload_ms := 0.0
## Milliseconds spent in `renderer.take_frame()` (PackedByteArray copy), cumulative.
var take_ms := 0.0
var _last_take_ms := 0.0
var _last_upload_ms := 0.0
var _last_took := false
var _frame_log: FileAccess
var _frame_log_prev := {}
## The free camera's falling-water look ([constant STREAM_KEY]).
var free_stream := FREE_STREAM_DEFAULT

## Camera centre in baseline raster pixels; x remains unwrapped round the ring.
var _center := Vector2.ZERO
var _center_to := Vector2.ZERO
var _zoom := 1.0
var _zoom_to := 1.0
var _zoom_anchor := Vector2.ZERO
var _zoom_anchor_world := Vector2.ZERO
var _zoom_anchor_active := false
var _scope: ColorRect
var _scope_material: ShaderMaterial
var _ease_s := PAN_EASE_S
var _dragging := false
var _drag_moved := false
var _press_at := Vector2.ZERO
var _mouse := Vector2(-1, -1)
var _image: Image
var _texture: ImageTexture
var _material: ShaderMaterial
## What to draw once the view has a size: ["live", session] or ["candidate", session, i].
var _pending: Array = []
var _static := false
var _process_ms := 0.0
## Why the renderer did not start, or "".
var _refused := ""
var _map_info := {}
var _map_generation := -1
var _map_pending := false
var _map_applied_frame := -1


func _ready() -> void:
	mouse_filter = Control.MOUSE_FILTER_STOP
	texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	_material = ShaderMaterial.new()
	var shader := Shader.new()
	shader.code = SHADER
	_material.shader = shader
	material = _material
	_scope = ColorRect.new()
	_scope.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_scope.mouse_filter = Control.MOUSE_FILTER_IGNORE
	_scope_material = ShaderMaterial.new()
	_scope_material.shader = SCOPE
	_scope.material = _scope_material
	add_child(_scope)


func _exit_tree() -> void:
	_close_frame_log()
	if renderer != null:
		renderer.detach()


# --- the contract --------------------------------------------------------------------------

func attach(p_session) -> void:
	session = p_session
	_static = false
	_pending = ["live", p_session]


func detach() -> void:
	_close_frame_log()
	if renderer != null:
		renderer.detach()
	session = null
	_pending = []
	_map_info = {}
	_map_pending = false


func show_view(view: Dictionary) -> void:
	detach()
	_static = true
	if view.has("source") and view.has("candidate"):
		_pending = ["candidate", view["source"], int(view["candidate"])]
	else:
		push_warning("WorldView: a view that names no candidate (source, candidate) cannot be rendered")


func reset_framing() -> void:
	_map_pending = not _map_info.is_empty()
	if free_camera and renderer != null:
		renderer.free_reset()
	stop_follow()
	_zoom_anchor_active = false
	_zoom = ZOOM_MIN
	_zoom_to = ZOOM_MIN
	_center = Vector2(baseline_size) * 0.5
	_center_to = _center
	_apply_pan()


## Installation can finish before the new renderer and its free rig exist. Keep the
## request until a free frame of this installed generation arrives.
func frame_map(info: Dictionary) -> void:
	_map_info = info.duplicate()
	_map_generation = int(session.status().get("generation", -1))
	reset_framing()


func map_framing_ready() -> bool:
	return frame_free and not _map_pending and frames_shown > _map_applied_frame


func _apply_map_overview() -> void:
	if not _map_pending or not frame_free or frame_generation != _map_generation:
		return
	var camera: Dictionary = renderer.free_camera()
	if camera.is_empty():
		return
	var w := float(_map_info["width"])
	var h := float(_map_info["height"])
	var d := float(_map_info["depth"])
	var distance := maxf(h * 1.5, minf(w, d) * 0.5)
	if _map_info.get("topology") == "torus":
		distance = minf(distance, minf(w, d) * 0.5)
	var focus_y := maxf(h * 0.5, h + 1.0 - distance * sin(deg_to_rad(MAP_PITCH)))
	renderer.free_follow(-1)
	renderer.free_set_focus(Vector3(w * 0.5, focus_y, d * 0.5))
	renderer.free_orbit(MAP_YAW - float(camera["yaw"]), MAP_PITCH - float(camera["pitch"]))
	# Torus overviews stay within half the shortest lap; normal zoom limits still apply.
	renderer.free_zoom(distance / maxf(float(camera["zoom"]), 0.001))
	_map_pending = false
	_map_applied_frame = frames_shown


func set_scope_enabled(enabled: bool) -> void:
	scope_enabled = enabled
	if _scope_material != null:
		_scope_material.set_shader_parameter("enabled", enabled)


## RTX-APP: whether the free camera may trace its sun in hardware (the app's setting; the GPU
## must have ray queries too, else the march draws the same picture). Process-wide: the first
## renderer to start opens the device with ray queries only if they are allowed then.
func set_ray_queries(on: bool) -> void:
	WorldRenderer.set_ray_queries(on)


func set_particle_level(level: String) -> void:
	particles = level
	if renderer != null:
		_apply_particles()


func particle_level() -> String:
	return renderer.particle_level() if renderer != null else particles


func _apply_particles() -> void:
	if particles == "":
		return
	var refused: String = renderer.set_particle_level(particles)
	if refused != "":
		push_warning("WorldView: particle level refused (%s)" % refused)


func set_highlight(id: int) -> void:
	highlighted = id
	if renderer != null:
		renderer.set_highlight(id)


func set_animal_motion(movement: String, subpixel: bool, startup := false) -> void:
	# A startup setting never undoes a viewer's change made before the renderer started.
	if startup and not motion.is_empty() and not motion[2]:
		return
	motion = [movement, subpixel, startup]
	if renderer != null:
		_apply_motion()


func animal_motion() -> Dictionary:
	return renderer.animal_motion() if renderer != null else {}


func _apply_motion() -> void:
	if motion.is_empty():
		return
	var refused: String = renderer.set_animal_motion(motion[0], motion[1], motion[2])
	if refused != "":
		push_warning("WorldView: animal settings refused (%s)" % refused)


func follow(id: int) -> void:
	following = id
	if free_camera and renderer != null:
		renderer.free_follow(id)


func stop_follow() -> void:
	following = -1
	if free_camera and renderer != null:
		renderer.free_follow(-1)


## Draw through the free camera (true) or today's view (false). A torus world is free camera
## only (WRAP-APP, his 2026-10-23 call): there `false` is refused and the V key does nothing.
func set_free_camera(on: bool) -> void:
	if not on and free_only():
		on = true
	free_camera = on
	_orbiting = false
	if renderer != null:
		_apply_free()
	material = null if free_camera or frame_free else _material
	queue_redraw()


## Whether the world shown has no fixed view (a torus world): the renderer says so once the
## world is staged.
func free_only() -> bool:
	return renderer != null and renderer.has_method("free_only") and renderer.free_only()


func _apply_free() -> void:
	renderer.set_free(free_camera)
	if free_camera:
		renderer.free_set_size(Vector2i(size))
		renderer.free_follow(following)
		if free_stream != FREE_STREAM_DEFAULT:
			renderer.free_set_stream(free_stream)


## The latest frame as framed now (its turn round the ring included), fitted into `size`
## with black bars, without anything drawn over the view.
func capture(target_size: Vector2i) -> Image:
	var out := Image.create_empty(maxi(target_size.x, 1), maxi(target_size.y, 1), false, Image.FORMAT_RGBA8)
	out.fill(Color.BLACK)
	if _image == null or size.x <= 0.0 or size.y <= 0.0:
		return out
	var scale := minf(float(target_size.x) / size.x, float(target_size.y) / size.y)
	var fit := Vector2i(maxi(1, int(size.x * scale)), maxi(1, int(size.y * scale)))
	var origin := (target_size - fit) / 2
	for y in fit.y:
		for x in fit.x:
			var p := Vector2((x + 0.5) * size.x / fit.x, (y + 0.5) * size.y / fit.y)
			var source := _screen_to_frame(p)
			if source.x >= 0.0:
				out.set_pixel(origin.x + x, origin.y + y, _image.get_pixel(int(source.x), int(source.y)))
	return out


## Why nothing is drawn: the renderer refused to start, or reported an error before its
## first frame. "" while it is on its way or once a frame is shown.
func problem() -> String:
	if _refused != "":
		return _refused
	if renderer != null and frames_shown == 0:
		return renderer.error()
	return ""


## One line of what the view costs, for the dev scene.
func perf_line() -> String:
	var s: Dictionary = renderer.stats() if renderer != null else {}
	var n := maxf(float(s.get("frames", 0)), 1.0)
	return "fps %.1f  godot frame %.2f ms (process %.2f)  frames %d  GPU %.2f ms  record %.2f ms  copy %.2f ms  upload %.2f ms  pack %.2f ms/tick (pack thread)  copy %.2f ms/tick (loop)  view %.2f ms" % [
		Performance.get_monitor(Performance.TIME_FPS),
		1000.0 / maxf(Performance.get_monitor(Performance.TIME_FPS), 0.001),
		Performance.get_monitor(Performance.TIME_PROCESS) * 1000.0, int(s.get("frames", 0)),
		float(s.get("gpu_ms", 0.0)) / n, float(s.get("record_ms", 0.0)) / n,
		float(s.get("copy_ms", 0.0)) / n, upload_ms / maxf(frames_shown, 1.0),
		float(s.get("pack_ms", 0.0)) / maxf(float(s.get("packs", 0)), 1.0),
		float(s.get("snapshot_ms", 0.0)) / maxf(float(s.get("snapshots", 0)), 1.0), _process_ms]


# --- frames ----------------------------------------------------------------------------------

func _process(delta: float) -> void:
	var started := Time.get_ticks_usec()
	if not _pending.is_empty() and size.x >= 1.0 and size.y >= 1.0:
		_begin()
	if renderer != null:
		_take_frame()
	_input_pan(delta)
	_follow()
	_zoom = lerpf(_zoom, _zoom_to, 1.0 - exp(-delta / ZOOM_EASE_S))
	if absf(_zoom - _zoom_to) < 0.0001:
		_zoom = _zoom_to
	if _zoom_anchor_active:
		_center = _zoom_anchor_world - _zoom_anchor * _step()
		_center_to = _zoom_anchor_world - _zoom_anchor * _base_step() / _zoom_to
		_zoom_anchor_active = _zoom != _zoom_to
	else:
		_center = _center.lerp(_center_to, 1.0 - exp(-delta / _ease_s))
	_apply_pan()
	if free_camera and renderer != null:
		var inside := _mouse.x >= 0.0 and input_enabled and not _dragging and not _orbiting
		renderer.free_set_pointer(_screen_to_picture(_mouse) if inside else Vector2(-1, -1), PICK_MIN_PX * 0.5)
	if _mouse.x >= 0.0 and input_enabled and not _dragging and not _orbiting:
		_hover(_mouse)
	_process_ms = (Time.get_ticks_usec() - started) / 1000.0
	if _frame_log != null:
		_write_frame_log(delta)


## Start the renderer (once, at this view's size) and hand it what to draw.
func _begin() -> void:
	var what := _pending
	_pending = []
	if renderer == null:
		renderer = WorldRenderer.new()
		var root := ProjectSettings.globalize_path("res://").path_join("..").simplify_path()
		var cfg := config_path if config_path != "" else DEFAULT_CONFIG
		if cfg.is_relative_path():
			cfg = root.path_join(cfg)
		var refused: String = renderer.start(cfg, root, Vector2i(size), FPS)
		if refused != "":
			push_error("WorldView: no renderer (%s)" % refused)
			_refused = refused
			renderer = null
			return
		if highlighted >= 0:
			renderer.set_highlight(highlighted)
		_apply_motion()
		_apply_particles()
		if free_camera:
			_apply_free()
	var lighting_refused: String = renderer.set_still_lighting(still_lighting)
	if lighting_refused != "":
		push_warning("WorldView: " + lighting_refused)
	match what[0]:
		"live":
			renderer.attach(what[1])
			_open_frame_log()
		"candidate":
			if input_enabled:
				renderer.show_candidate(what[1], what[2])
			else:
				renderer.show_thumbnail(what[1], what[2])


func _open_frame_log() -> void:
	var path := OS.get_environment("CUBARIUM_FRAME_LOG").strip_edges()
	if path == "" or _static or _frame_log != null:
		return
	_frame_log = FileAccess.open(path, FileAccess.WRITE)
	if _frame_log != null:
		_frame_log_prev = renderer.stats() if renderer != null else {}
		RenderingServer.viewport_set_measure_render_time(get_viewport().get_viewport_rid(), true)


func _close_frame_log() -> void:
	if _frame_log != null:
		_frame_log.flush()
		_frame_log.close()
		_frame_log = null
	_frame_log_prev = {}


func _write_frame_log(delta: float) -> void:
	var s1: Dictionary = renderer.stats() if renderer != null else {}
	var s0 := _frame_log_prev
	_frame_log_prev = s1
	var d := func(k: String) -> float: return float(s1.get(k, 0.0)) - float(s0.get(k, 0.0))
	var nf: float = d.call("pass_fixed_n")
	var nfree: float = d.call("pass_free_n")
	var passes := {}
	for k in s1.keys():
		var key := str(k)
		if key.begins_with("pass_") and key.ends_with("_ms"):
			var n := nf if key.begins_with("pass_fixed_") else nfree
			if n > 0.0:
				passes[key.trim_prefix("pass_").trim_suffix("_ms")] = d.call(key) / n
	var vp := get_viewport().get_viewport_rid()
	var line := {
		"t_ms": Time.get_ticks_msec(),
		"frame_ms": delta * 1000.0,
		"fps": Performance.get_monitor(Performance.TIME_FPS),
		"process_ms": Performance.get_monitor(Performance.TIME_PROCESS) * 1000.0,
		"view_process_ms": _process_ms,
		"took": _last_took,
		"take_ms": _last_take_ms,
		"upload_ms": _last_upload_ms,
		"bridge_ms": _last_take_ms + _last_upload_ms,
		"raster": [raster_size.x, raster_size.y],
		"free": frame_free,
		"zoom": _zoom,
		"godot": {
			"render_gpu_ms": RenderingServer.viewport_get_measured_render_time_gpu(vp),
			"render_cpu_ms": RenderingServer.viewport_get_measured_render_time_cpu(vp),
			"setup_cpu_ms": RenderingServer.get_frame_setup_time_cpu(),
		},
		"renderer_frames": d.call("frames"),
		"gpu_ms": d.call("gpu_ms"),
		"record_ms": d.call("record_ms"),
		"copy_ms": d.call("copy_ms"),
		"free_gpu_ms": d.call("free_gpu_ms"),
		"free_wall_ms": d.call("free_wall_ms"),
		"free_latency_ms": d.call("free_latency_ms"),
		"free_water_listed": d.call("free_water_listed") / maxf(nfree, 1.0) if nfree > 0.0 else 0.0,
		"passes": passes,
	}
	_frame_log.store_line(JSON.stringify(line))


func _take_frame() -> void:
	var t0 := Time.get_ticks_usec()
	var f = renderer.take_frame()
	var t_take := (Time.get_ticks_usec() - t0) / 1000.0
	if f == null:
		_last_took = false
		_last_take_ms = 0.0
		_last_upload_ms = 0.0
		return
	take_ms += t_take
	_last_took = true
	_last_take_ms = t_take
	var at := Time.get_ticks_usec()
	var w := int(f["width"])
	var h := int(f["height"])
	var img := Image.create_from_data(w, h, false, Image.FORMAT_RGBA8, f["rgba"])
	if _texture == null or Vector2i(w, h) != raster_size:
		_texture = ImageTexture.create_from_image(img)
	else:
		_texture.update(img)
	var t_up := (Time.get_ticks_usec() - at) / 1000.0
	upload_ms += t_up
	_last_upload_ms = t_up
	_image = img
	var fresh := int(f["generation"]) != frame_generation or baseline_size == Vector2i.ZERO
	raster_size = Vector2i(w, h)
	baseline_size = Vector2i(int(f.get("ring_width", w)), int(f.get("full_height", h)))
	frame_s = int(f.get("s", 1))
	frame_base_s = int(f.get("base_s", 1))
	frame_factor = float(frame_s) / maxf(float(frame_base_s), 1.0)
	frame_view_x = int(f["view_x"])
	frame_view_y = int(f.get("view_y", 0))
	frame_generation = int(f["generation"])
	frame_tick = int(f["tick"])
	frame_free = bool(f.get("free", false))
	if frame_free and not free_camera and free_only():
		# A torus world opened in the free camera: the view follows it (its size, follow, keys).
		set_free_camera(true)
	material = null if free_camera or frame_free else _material
	frames_shown += 1
	_apply_map_overview()
	lighting_ready = bool(f.get("lighting_ready", true))
	settled = bool(f.get("settled", lighting_ready))
	if fresh and not frame_free:
		reset_framing()
	_material.set_shader_parameter("raster_size", Vector2(raster_size))
	queue_redraw()
	# A still thumbnail's last picture is kept; its renderer's GPU memory goes.
	if _static and not input_enabled and settled:
		renderer.release()


func _draw() -> void:
	if _texture != null:
		if free_camera and not frame_free:
			# While the free core warms, cover the view with the temporary strip image.
			# Its fixed-projection shader deliberately adds bars and must not size this view.
			draw_texture_rect_region(_texture, Rect2(Vector2.ZERO, size), _cover_source_rect())
		else:
			draw_texture_rect(_texture, Rect2(Vector2.ZERO, size), false)
	else:
		draw_rect(Rect2(Vector2.ZERO, size), Color.BLACK)


func _cover_source_rect() -> Rect2:
	var raster := Vector2(raster_size)
	var scale := maxf(size.x / maxf(raster.x, 1.0), size.y / maxf(raster.y, 1.0))
	var source := size / maxf(scale, 0.001)
	return Rect2((raster - source) * 0.5, source)


# --- framing -------------------------------------------------------------------------------

## Baseline raster pixels per screen pixel at the overview and at the drawn zoom.
func _base_step() -> float:
	if baseline_size.x <= 0 or size.x <= 0.0 or size.y <= 0.0:
		return 1.0
	return maxf(baseline_size.x / size.x, baseline_size.y / size.y)


func _step() -> float:
	return _base_step() / _zoom


## Bounds on the camera centre: when the full strip fits vertically it stays centred.
func _y_range(zoom := -1.0) -> Vector2:
	var z := _zoom if zoom < 0.0 else zoom
	var half_visible := size.y * _base_step() / z * 0.5
	var height := float(baseline_size.y)
	return Vector2(half_visible, height - half_visible) if half_visible * 2.0 < height else Vector2.ONE * height * 0.5


func _wrapped_delta(x: float, width: float) -> float:
	return fposmod(x + width * 0.5, width) - width * 0.5


## The current camera centre inside the latest cropped detail frame, the short way round.
func _source_center() -> Vector2:
	var rw := float(maxi(baseline_size.x, 1)) * frame_factor
	var frame_center := float(frame_view_x) + raster_size.x * 0.5
	return Vector2(raster_size.x * 0.5 + _wrapped_delta(_center.x * frame_factor - frame_center, rw),
		_center.y * frame_factor - frame_view_y)


func _wrap_frame() -> bool:
	return raster_size.x >= baseline_size.x * frame_factor


func _apply_pan() -> void:
	var r := _y_range()
	var target := _y_range(_zoom_to)
	_center_to.y = clampf(_center_to.y, target.x, target.y)
	_center.y = clampf(_center.y, r.x, r.y)
	if renderer != null and baseline_size.x > 0:
		renderer.set_camera(_zoom, _center, Vector2i(size))
	if _material != null:
		_material.set_shader_parameter("view_size", size)
		_material.set_shader_parameter("raster_size", Vector2(raster_size))
		_material.set_shader_parameter("world_size", Vector2(baseline_size) * frame_factor)
		_material.set_shader_parameter("camera_center", _center * frame_factor)
		_material.set_shader_parameter("source_center", _source_center())
		_material.set_shader_parameter("step_px", _step() * frame_factor)
		_material.set_shader_parameter("wrap_frame", _wrap_frame())
	if _scope_material != null:
		_scope_material.set_shader_parameter("view_size", size)
		_scope_material.set_shader_parameter("zoom", _zoom)
		_scope_material.set_shader_parameter("enabled", scope_enabled)
	queue_redraw()


## The baseline projected world under a screen point; off the picture returns (-1, -1).
func _baseline_at(p: Vector2) -> Vector2:
	if baseline_size.x <= 0 or not Rect2(Vector2.ZERO, size).has_point(p):
		return Vector2(-1, -1)
	var delta := (p - size * 0.5) * _step()
	var world := _center + delta
	if absf(delta.x) >= baseline_size.x * 0.5 or world.y < 0.0 or world.y >= baseline_size.y:
		return Vector2(-1, -1)
	world.x = fposmod(world.x, float(baseline_size.x))
	return world


## Shared source transform for snapshots and the presentation shader.
func _screen_to_frame(p: Vector2) -> Vector2:
	if frame_free:
		var q := _screen_to_picture(p)
		return q if q.x >= 0.0 else Vector2(-1, -1)
	if _baseline_at(p).x < 0.0:
		return Vector2(-1, -1)
	var source := _source_center() + (p - size * 0.5) * _step() * frame_factor
	if _wrap_frame():
		source.x = fposmod(source.x, float(maxi(baseline_size.x, 1)) * frame_factor)
	if source.x < 0.0 or source.x >= raster_size.x or source.y < 0.0 or source.y >= raster_size.y:
		return Vector2(-1, -1)
	return source


## A screen point in the free camera's picture (drawn over the whole view); (-1, -1) off it.
func _screen_to_picture(p: Vector2) -> Vector2:
	if size.x <= 0.0 or size.y <= 0.0 or raster_size.x <= 0 or not Rect2(Vector2.ZERO, size).has_point(p):
		return Vector2(-1, -1)
	return Vector2(floorf(p.x * raster_size.x / size.x), floorf(p.y * raster_size.y / size.y))


## Baseline world raster pixel for picking; (-1, -1) outside the shown picture.
func screen_to_raster(p: Vector2) -> Vector2i:
	var at := _baseline_at(p)
	return Vector2i(-1, -1) if at.x < 0.0 else Vector2i(int(floor(at.x)), int(floor(at.y)))


## A baseline world raster pixel's centre as a screen point, the inverse of picking.
func raster_to_screen(r: Vector2) -> Vector2:
	var delta := Vector2(_wrapped_delta(r.x + 0.5 - _center.x, float(maxi(baseline_size.x, 1))), r.y + 0.5 - _center.y)
	return size * 0.5 + delta / _step()


# --- input ---------------------------------------------------------------------------------

func _gui_input(event: InputEvent) -> void:
	if not _input_allowed():
		_dragging = false
		_orbiting = false
		return
	if event is InputEventMouseMotion:
		_mouse = event.position
	if tool != null and tool.tool_input(event):
		accept_event()
		return
	if free_camera and renderer != null:
		_free_gui_input(event)
		return
	if event is InputEventMouseButton and event.pressed and event.button_index in [MOUSE_BUTTON_WHEEL_UP, MOUSE_BUTTON_WHEEL_DOWN]:
		var direction := 1.0 if event.button_index == MOUSE_BUTTON_WHEEL_UP else -1.0
		zoom_at(_zoom_to * pow(ZOOM_WHEEL_STEP, direction * maxf(event.factor, 1.0)), event.position)
		accept_event()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT:
		if event.pressed:
			_dragging = true
			_drag_moved = false
			_press_at = event.position
		else:
			if _dragging and not _drag_moved:
				_hover(event.position)
				animal_clicked.emit(hovered)
			_dragging = false
		accept_event()
	elif event is InputEventMouseMotion:
		_mouse = event.position
		if _dragging:
			if not _drag_moved and event.position.distance_to(_press_at) > CLICK_SLOP_PX:
				_drag_moved = true
				_drag_by(event.position - _press_at)
			elif _drag_moved:
				_drag_by(event.relative)


func _free_gui_input(event: InputEvent) -> void:
	if event is InputEventMouseButton and event.pressed and event.button_index in [MOUSE_BUTTON_WHEEL_UP, MOUSE_BUTTON_WHEEL_DOWN]:
		var direction := 1.0 if event.button_index == MOUSE_BUTTON_WHEEL_UP else -1.0
		if event.alt_pressed:
			renderer.free_step_slice(int(direction))
		else:
			renderer.free_zoom(pow(ZOOM_WHEEL_STEP, -direction * maxf(event.factor, 1.0)))
		accept_event()
	elif event is InputEventMouseButton and event.button_index in [MOUSE_BUTTON_RIGHT, MOUSE_BUTTON_MIDDLE]:
		_orbiting = event.pressed
		accept_event()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT:
		if event.pressed:
			_dragging = true
			_drag_moved = false
			_press_at = event.position
		else:
			if _dragging and not _drag_moved:
				_hover(event.position)
				animal_clicked.emit(hovered)
				var d: Dictionary = renderer.free_pick()
				cell_clicked.emit(d.get("cell", Vector3i(-1, -1, -1)))
			_dragging = false
		accept_event()
	elif event is InputEventMouseMotion:
		_mouse = event.position
		if _orbiting:
			renderer.free_orbit(-event.relative.x * FREE_TURN_PER_PX, event.relative.y * FREE_TILT_PER_PX)
		elif _dragging:
			if not _drag_moved and event.position.distance_to(_press_at) > CLICK_SLOP_PX:
				_drag_moved = true
				stop_follow()
				renderer.free_pan_pixels(_picture_delta(event.position - _press_at))
			elif _drag_moved:
				renderer.free_pan_pixels(_picture_delta(event.relative))


## Screen pixels as picture pixels (the free camera's picture covers the view).
func _picture_delta(d: Vector2) -> Vector2:
	if size.x <= 0.0 or size.y <= 0.0 or raster_size.x <= 0:
		return d
	return Vector2(d.x * raster_size.x / size.x, d.y * raster_size.y / size.y)


func _notification(what: int) -> void:
	if what == NOTIFICATION_MOUSE_EXIT:
		_mouse = Vector2(-1, -1)
		if not _dragging:
			_set_hovered(-1)
	elif what == NOTIFICATION_RESIZED:
		_apply_pan()
		if free_camera and renderer != null:
			renderer.free_set_size(Vector2i(size))


func _drag_by(px: Vector2) -> void:
	stop_follow()
	_zoom_anchor_active = false
	_center_to -= px * _step()
	_ease_s = DRAG_EASE_S


func _input_pan(delta: float) -> void:
	if free_camera and renderer != null:
		_free_input_pan(delta)
		return
	if not _input_allowed() or baseline_size.x <= 0:
		return
	var dir := Vector2.ZERO
	if Input.is_key_pressed(KEY_LEFT) or Input.is_key_pressed(KEY_A):
		dir.x -= 1.0
	if Input.is_key_pressed(KEY_RIGHT) or Input.is_key_pressed(KEY_D):
		dir.x += 1.0
	if Input.is_key_pressed(KEY_UP) or Input.is_key_pressed(KEY_W):
		dir.y -= 1.0
	if Input.is_key_pressed(KEY_DOWN) or Input.is_key_pressed(KEY_S):
		dir.y += 1.0
	var stick := Vector2(Input.get_joy_axis(0, JOY_AXIS_LEFT_X), Input.get_joy_axis(0, JOY_AXIS_LEFT_Y))
	if stick.length() > STICK_DEADZONE:
		dir += stick
	if dir == Vector2.ZERO:
		if not _dragging and following < 0:
			_ease_s = PAN_EASE_S
		return
	stop_follow()
	_zoom_anchor_active = false
	_center_to += dir.limit_length(1.0) * PAN_SPEED * size.x * _step() * delta
	_ease_s = PAN_EASE_S


func _free_input_pan(delta: float) -> void:
	if not _input_allowed():
		return
	var dir := Vector2.ZERO
	if Input.is_key_pressed(KEY_LEFT) or Input.is_key_pressed(KEY_A):
		dir.x -= 1.0
	if Input.is_key_pressed(KEY_RIGHT) or Input.is_key_pressed(KEY_D):
		dir.x += 1.0
	if Input.is_key_pressed(KEY_UP) or Input.is_key_pressed(KEY_W):
		dir.y -= 1.0
	if Input.is_key_pressed(KEY_DOWN) or Input.is_key_pressed(KEY_S):
		dir.y += 1.0
	var stick := Vector2(Input.get_joy_axis(0, JOY_AXIS_LEFT_X), Input.get_joy_axis(0, JOY_AXIS_LEFT_Y))
	if stick.length() > STICK_DEADZONE:
		dir += stick
	# The screen's edge, while the pointer is in the view and the window has the focus.
	if _mouse.x >= 0.0 and not _dragging and not _orbiting and get_window().has_focus():
		if _mouse.x < FREE_EDGE_PX:
			dir.x -= 1.0
		elif _mouse.x >= size.x - FREE_EDGE_PX:
			dir.x += 1.0
		if _mouse.y < FREE_EDGE_PX:
			dir.y -= 1.0
		elif _mouse.y >= size.y - FREE_EDGE_PX:
			dir.y += 1.0
	if dir != Vector2.ZERO:
		stop_follow()
		# Today's pan speed: PAN_SPEED view widths a second, here in picture heights.
		var k := PAN_SPEED * size.x / maxf(size.y, 1.0) * delta
		var d := dir.limit_length(1.0) * k
		renderer.free_pan_views(d.x, -d.y)
	var turn := 0.0
	if Input.is_key_pressed(KEY_Q):
		turn -= 1.0
	if Input.is_key_pressed(KEY_E):
		turn += 1.0
	if turn != 0.0:
		renderer.free_orbit(turn * FREE_TURN_PER_S * delta, 0.0)


## Pan by a scripted amount (view widths round the ring, view heights down), eased: the dev
## scene's pan.
func pan_by(views: Vector2) -> void:
	stop_follow()
	_zoom_anchor_active = false
	_center_to += Vector2(views.x * size.x, views.y * size.y) * _step()
	_ease_s = FOLLOW_EASE_S


func _follow() -> void:
	if free_camera or following < 0 or renderer == null or baseline_size.x <= 0:
		return
	var at: Vector2 = renderer.animal_at(following)
	if at.x < 0.0:
		stop_follow()
		return
	_zoom_anchor_active = false
	_center_to.x = _center.x + _wrapped_delta(at.x - _center.x, float(baseline_size.x))
	_center_to.y = at.y
	_ease_s = FOLLOW_EASE_S


func _input_allowed() -> bool:
	if not input_enabled or not is_visible_in_tree():
		return false
	var focus := get_viewport().gui_get_focus_owner()
	return not (focus is LineEdit or focus is TextEdit)


func _unhandled_key_input(event: InputEvent) -> void:
	if not (_input_allowed() and event is InputEventKey and event.pressed and not event.echo):
		return
	if tool != null and tool.tool_key(event):
		get_viewport().set_input_as_handled()
		return
	if event.physical_keycode == KEY_HOME:
		reset_framing()
		get_viewport().set_input_as_handled()
	elif event.physical_keycode == FREE_KEY:
		set_free_camera(not free_camera)
		get_viewport().set_input_as_handled()
	elif event.physical_keycode == STREAM_KEY and free_camera and renderer != null:
		free_stream = "flat" if free_stream == "sheet" else "sheet"
		renderer.free_set_stream(free_stream)
		get_viewport().set_input_as_handled()


## Set an eased zoom with the world point under the cursor held still, except at y bounds.
func zoom_at(value: float, p: Vector2) -> void:
	if baseline_size.x <= 0:
		return
	var next := clampf(value, ZOOM_MIN, ZOOM_MAX)
	if is_equal_approx(next, _zoom_to):
		return
	stop_follow()
	_zoom_anchor = p - size * 0.5
	_zoom_anchor_world = _center + _zoom_anchor * _step()
	_zoom_to = next
	_center_to = _zoom_anchor_world - _zoom_anchor * _base_step() / _zoom_to
	_zoom_anchor_active = true


# --- picking -------------------------------------------------------------------------------

## The animal under screen point `p`: the renderer's projection inverted, or the nearest
## drawn body within half the smallest pick box.
func pick(p: Vector2) -> int:
	if renderer == null:
		return -1
	if free_camera:
		return int(renderer.free_pick().get("animal", -1))
	var r := screen_to_raster(p)
	if r.x < 0:
		return -1
	return renderer.pick(r.x, r.y, PICK_MIN_PX * 0.5 * _step())


## Where animal `id` is on screen, or (-1, -1) when it is not drawn.
func animal_screen(id: int) -> Vector2:
	if renderer == null:
		return Vector2(-1, -1)
	if frame_free:
		var q: Vector2 = renderer.free_animal_screen(id)
		return Vector2(-1, -1) if q.x < 0.0 or raster_size.x <= 0 else Vector2(q.x * size.x / raster_size.x, q.y * size.y / raster_size.y)
	var at: Vector2 = renderer.animal_at(id)
	return Vector2(-1, -1) if at.x < 0.0 else raster_to_screen(at)


## The free camera's newest pick under the cursor (`WorldRenderer.free_pick`); {} when the
## free camera is off or has not picked yet.
func free_pick() -> Dictionary:
	if renderer == null or not free_camera:
		return {}
	return renderer.free_pick()


## Where voxel point `p` is on screen in the free camera's newest frame, or (-1, -1) when it is
## behind the camera, not known, or the renderer has no `free_world_screen` (ORDERS-BRUSH).
func world_screen(p: Vector3) -> Vector2:
	if renderer == null or not frame_free or raster_size.x <= 0 or not renderer.has_method("free_world_screen"):
		return Vector2(-1, -1)
	var q: Vector2 = renderer.free_world_screen(p)
	return Vector2(-1, -1) if q.x < 0.0 else Vector2(q.x * size.x / raster_size.x, q.y * size.y / raster_size.y)


## Move the free camera's focus to voxel point `p`, keeping yaw, pitch and zoom.
func set_focus(p: Vector3) -> void:
	if renderer == null or not free_camera or not renderer.has_method("free_set_focus"):
		return
	stop_follow()
	renderer.free_set_focus(p)


## The free camera's focus (voxels), or null while it is off.
func free_focus() -> Variant:
	if renderer == null or not free_camera:
		return null
	var c: Dictionary = renderer.free_camera()
	return c.get("focus")


func _hover(p: Vector2) -> void:
	_set_hovered(pick(p))


func _set_hovered(id: int) -> void:
	if id != hovered:
		hovered = id
		animal_hovered.emit(id)
