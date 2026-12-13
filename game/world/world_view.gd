class_name WorldView
extends Control
## **The world, drawn by the Rust renderer** (H1 of design/handoffs/hybrid-renderer-2026-10-07.md,
## D-0005): the render core for live worlds, the fixed voxel walk for candidates.
## Core frames fill the view; fixed-view frames use the desktop fit and nearest upscale. The
## session loop copies snapshots for a pack thread; a presenter alone owns the GPU state
## (`WorldRenderer`). This node takes its newest frame each `_process`.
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
## - `capture_pair_async(size, done)`: `capture_async`'s thumbnail and, from the same frame,
##   the makings of the save's backdrop (`backdrop_source`), without waiting on the GPU.
## - `problem() -> String`: why nothing is drawn yet, when the renderer did not start or
##   gave up ("" otherwise), so a thumbnail can say so instead of staying blank.
##
## Mouse wheel zooms toward the pointer (1–4×); Home restores the overview. Drag,
## arrows/WASD and the left stick pan in both axes. The camera lives in baseline raster
## coordinates: Rust renders integer detail tiers and cropped frames, while Godot smooths
## the fractional camera movement and zoom without changing the world projection.
##
## **Free camera** (RC-GODOT, roadmap §8 Q9; the keys and speeds are a study choice, the
## UI is Wrysk's): `set_free_camera(on)`. The Rust renderer draws the world through its
## render core from a camera it eases toward the one asked: right or middle drag orbits
## (turn and tilt), the wheel zooms toward the focus, Alt+wheel steps the max visible level,
## WASD/arrows and the left stick pan, Q/E turn, left drag pans, Home
## frames it from today's view again. CAM (Wrysk 2026-12-01: "panning should feel 1:1 with
## the mouse movement at all zoom levels"): a left drag holds the surface under its press
## under the cursor (`free_pan_begin`, `free_pan_to`, `free_pan_end`), and the keys' pan moves
## the ground seen at the picture's middle `PAN_SPEED` view widths a second, at every zoom. A
## click picks what the core's surface output names under the cursor: `animal_clicked(id)`,
## and `cell_clicked(cell)` for the voxel.
##
## **The app's live world: the render core, the free camera by default** (APP-LOCKED-ORTHO,
## Wrysk 2026-10-25: "the two render modes were the same for everything but the camera";
## CAM, Wrysk 2026-12-01: "orbit / free camera should always be the world default. make the
## toggle in settings and not a keybind"). A live world (`attach`) is drawn through the
## render core only (`WorldRenderer.set_core_only`; the fixed view stays for the LED cube,
## the panel and the CLI), strip and torus alike, and its first picture is the core's. The
## camera starts free (orbit, tilt and the controls above), framed as Home frames it. The
## Settings page's Fixed Camera ("for ambient mode"; the shell stores it under [view]
## `fixed_camera`) locks it, at once and for every world after (`set_camera_locked`,
## `camera_locked`): orthographic, from a cardinal side at the fixed view's elevation (a torus
## has four; a ring its two long sides, APP-LOCKED-ORTHO-2), or straight down. Locked, Q/E
## snap to the next side (eased), T looks straight down and back, pans and the wheel's zoom
## work as in the free camera, and orbit drags do nothing. No key frees or locks it. The keys
## are placeholders (Wrysk's).
##
## **A tool** (ORDERS-UI-SHELL): `tool` (the colony HUD, ui/colony/colony_hud.gd) sees pointer
## events and keys first, through `tool_input(event) -> bool` and `tool_key(event) -> bool`;
## what it uses the view leaves alone (an armed brush takes the left button; Shift + wheel
## sizes it). For it: `free_pick()`, `world_screen(voxels)`, `set_focus(voxels)`, `free_focus()`.

signal animal_hovered(id: int)
signal animal_clicked(id: int)
## Free camera only: the voxel under a click (−1s for sky).
signal cell_clicked(cell: Vector3i)
## DRONE-SCREEN: the drone view went on or off (`drone`).
signal drone_changed(on: bool)

## The presentation config (lighting tier, `[light]`, haze, `px_per_voxel`), relative to the
## repository root.
const DEFAULT_CONFIG := "config/desktop/terrarium.toml"
const FPS := 60.0
## FRAME-HANDOFF: frames through the shared slots compared byte for byte with their
## read-back before the slots are shown ([method _checked]).
const HANDOFF_CHECK_FRAMES := 3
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
## The free camera's controls (study choices): degrees a dragged pixel turns and tilts,
## degrees a second Q/E turns.
## APP-LOCKED-ORTHO's placeholder keys: the locked view's quarter turns and its top-down view.
const SIDE_PREV_KEY := KEY_Q
const SIDE_NEXT_KEY := KEY_E
const TOP_KEY := KEY_T
## Study choice (APP-FRAME, Wrysk 2026-10-20): the free camera's falling water is RC-STREAM's
## soft sheet ("sheet", C) by default; this key toggles RC-WATER's flat rule ("flat") and back.
const STREAM_KEY := KEY_B
const FREE_STREAM_DEFAULT := "sheet"
const FREE_TURN_PER_PX := 0.25
const FREE_TILT_PER_PX := 0.2
const FREE_TURN_PER_S := 90.0
## DRONE (Wrysk 2026-12-09, card 20261209-66wk9 A): this key flies the free camera like a
## first-person drone and back. Flying, a right or middle drag turns the view in place about
## the eye (the pointer hidden and held while it drags), Q/E turn in place, WASD fly along the
## look, Space and Ctrl fly straight up and down, Shift flies faster, and the wheel sets the
## speed. Home goes back to the orbit camera's opening view.
const DRONE_KEY := KEY_V
## DRONE-THIRD (Wrysk, card 20261209-s5pmk): flying, this key switches between the drone's own
## eye and the drone seen from behind (third person). Each flight starts in first person.
const THIRD_KEY := KEY_C
const DroneFace := preload("res://world/drone_face.gd")
## DRONE: flying speed, voxels a second: the start, the wheel's step per notch, the limits,
## and what Shift multiplies it by.
const DRONE_SPEED_START := 48.0
const DRONE_SPEED_STEP := 1.25
const DRONE_SPEED_MIN := 2.0
const DRONE_SPEED_MAX := 800.0
const DRONE_BOOST := 4.0
## DRONE-FEEL (Wrysk 2026-12-09: "it moves way too slowly ... when its high up we're gonna want
## to move it fast"): the speed is the wheel's base times the eye's height above the ground under
## it over DRONE_HEIGHT_UNIT voxels, held to 1..DRONE_HEIGHT_MAX (slow and fine near the ground,
## fast high up); times a hold ramp from 1 to DRONE_RAMP_MAX over DRONE_RAMP_S of any move key
## held; times DRONE_BOOST with Shift; never over DRONE_SPEED_CAP voxels a second.
const DRONE_HEIGHT_UNIT := 24.0
const DRONE_HEIGHT_MAX := 8.0
const DRONE_RAMP_MAX := 3.0
const DRONE_RAMP_S := 1.5
const DRONE_SPEED_CAP := 2000.0
## DRONE-FEEL: the velocity eases toward the keys' (exponentially, these time constants, s):
## about 95 % of the way in 0.25 s building up, in 0.12 s stopping. A tap is a small nudge.
const DRONE_EASE_UP_S := 0.083
const DRONE_EASE_STOP_S := 0.04
## A plain map-editor overview, steered through the normal free-camera controls.
const MAP_YAW := 45.0
const MAP_PITCH := 45.0
## ZOOM-LATCH (Wrysk 2026-12-05: the zoom "takes the new raycast point (or object) as the
## reference anchor and gets all glitchy and unusable"): a wheel gesture's first notch picks the
## anchor (`free_wheel_zoom`) and its later notches zoom about that one (`free_wheel_zoom_held`).
## The gesture ends, so the next notch picks again, once the pointer is more than
## ZOOM_ANCHOR_MOVE_PX from where it began, the wheel has been quiet ZOOM_ANCHOR_QUIET_S, or a
## button press starts another gesture. 6 px is past a still hand's jitter on a wheel; 0.4 s is
## longer than the gap between notches of one spin and shorter than a deliberate pause.
const ZOOM_ANCHOR_MOVE_PX := 6.0
const ZOOM_ANCHOR_QUIET_S := 0.4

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
			_world_clicks.drop()
			_set_hovered(-1)

## A presentation config to use instead of the desktop terrarium's (an absolute path, or
## relative to the repository root). Set before `attach` or `show_view`.
var config_path := ""

var session = null
var renderer = null
## CAM-POSE: a loaded save's camera pose asked (`open_at`) before the renderer started, for it
## to take when it does; null none.
var _opening = null
## The colony HUD while colony mode is on (see the header), else null.
var tool = null
## PLAN-VIEW: the plan view mode as asked for (`set_plan_mode`), its treatment ("" the
## renderer's own) and its white highlight cells.
var plan_mode := false
var plan_treatment := ""
var plan_highlight: Array[Vector3i] = []
## SHADE-LIVE: the solid treatment's share of the volumetric shading asked for this session
## (`set_plan_solid_shading`, the dev menu), −1 none (the config's or the preset's).
var plan_solid_share := -1.0
## The free camera is asked for (it draws once the renderer's free frames arrive), and the
## latest frame shown is one of its frames.
var free_camera := false
var frame_free := false
## APP-LOCKED-ORTHO: the free camera is asked locked (orthographic, cardinal sides or top
## down) rather than free ([method set_camera_locked]). CAM: free by default; the shell sets
## it from the Settings page's Fixed Camera.
var camera_locked := false
## DRONE: whether the free camera is flown like a drone ([constant DRONE_KEY]).
var drone := false:
	set(on):
		if drone != on:
			drone = on
			drone_changed.emit(on)
## DRONE-THIRD: whether the drone is seen from behind ([constant THIRD_KEY]), and its face.
var drone_third := false
var drone_face = null
var drone_speed := DRONE_SPEED_START
## DRONE-FEEL: the eye's eased velocity (voxels a second: right, up, forward) and how long a move
## key has been held (the hold ramp; 0 when none is).
var drone_velocity := Vector3.ZERO
var _drone_held_s := 0.0
## DRONE: where a look drag was pressed: the pointer comes back there when it is let go.
var _drone_look_at := Vector2(-1, -1)
var _orbiting := false
## ORBIT-PIVOT: the picture pixel an orbit drag was pressed at; the pick stays there while it
## drags, so the renderer can read the surface it turns about.
var _orbit_at := Vector2(-1, -1)
## ZOOM-LATCH: where the running wheel gesture began ((−1, −1): none) and how long the wheel has
## been quiet since its last notch.
var _wheel_at := Vector2(-1, -1)
var _wheel_quiet_s := 0.0
## PLAN-VIEW: the picture pixel the pick is held at while a click waits for it ((−1, −1): none).
var _pick_hold := Vector2(-1, -1)
var _world_clicks := preload("res://ui/colony/pick_clicks.gd").new(_on_world_pick)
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
## MODELS-WORLD: the building candidates asked for (`set_building_model`), subject -> name.
var building_models := {}
var fine_override: Variant = null
## The fine detail asked for (`set_fine_detail`); "" for the config's.
var fine_detail_override := ""
## The rigged fine animals' style asked for (`set_fine_animal_draw`); "" for the config's.
var fine_draw_override := ""
var antialiasing_override := ""
var render_scale_override := 0
var vine_fine_override: Variant = null
var sun_shadows_override := ""
## HDR-OUTPUT: display output format and HDR tone knobs (off by default: SDR unchanged).
var hdr_output_enabled := false
var hdr_paper_white_nits := 200.0
var hdr_peak_nits := 1000.0
var _hdr_override := false
var _hdr_window_applied := false
var _image_hdr := false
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
## Milliseconds spent taking frames into Godot's `PackedByteArray`, cumulative.
var take_ms := 0.0
## Milliseconds spent turning frames into the texture (create/set_data + upload), cumulative.
var upload_ms := 0.0
var _last_take_ms := 0.0
var _last_upload_ms := 0.0
var _last_handoff_service_ms := 0.0
var _last_handoff_upload_ms := 0.0
var _last_cpu_upload_ms := 0.0
var _last_took := false
var _last_frame_path := ""
var _frame_log: FileAccess
var _frame_log_prev := {}
## RF-VRAM: `--print-world-fps` ([method print_world_fps_asked]): the last line's stats and when.
var _world_fps_on := print_world_fps_asked()
var _world_fps_prev := {}
var _world_fps_at := 0
## FRAME-HANDOFF: how a live world's frames reach the texture this view draws, chosen once
## when the renderer starts: "gpu" (the default where it can run: they come in images shared
## with the renderer's GPU device and are copied into the texture on the GPU, once the first
## few passed a byte-for-byte self-check; any frame that cannot comes the CPU way), "verify"
## (as "gpu", every frame read back too and compared once copied: the harnesses'), or "cpu"
## (their bytes: `CUBARIUM_FRAME_HANDOFF=cpu`, `frame_handoff = false` under [view] in the
## settings file ([method set_frame_handoff]), or no RenderingDevice: headless, Compatibility).
var frame_path := ""
## The settings file's switch ([method set_frame_handoff]); the environment's wins.
var frame_handoff := true
## FRAME-HANDOFF: what the GPU handoff is doing ("" before it was asked for; then the
## renderer's `handoff_state()` or why it never started), frames that came through it, and
## the verify mode's comparisons (the same bytes, or not).
var handoff_state := ""
var handoff_frames := 0
var verify_same := 0
var verify_differ := 0
var verify_first_differ := []
## How the newest frame came: "gpu" or "cpu".
var last_frame_path := ""
## S1 BRIDGE-REUSE: reuse one `Image` via `set_data` (`false` in A/B base arm uses `create_from_data`).
var reuse_image := true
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
## DRONE-FEEL: whether the left drag under way pans the free camera (not one begun flying).
var _drag_pans := false
var _mouse := Vector2(-1, -1)
## The newest frame as an Image: the CPU path's, or read back from the GPU texture on demand
## ([method frame_image]).
var _image: Image
## SAVE-BACKDROP-FIX: `_image` was handed to a save (`capture_pair_async`), whose backdrop is made
## from it later off the app's thread: the next CPU frame goes into a fresh Image, never into it.
var _image_lent := false
var _texture: Texture2D
## FRAME-HANDOFF: the RenderingDevice, the texture the shared slots are copied into, its size,
## and the Texture2DRD over it this view draws while frames come that way.
var _rd: RenderingDevice
var _display := RID()
var _display_size := Vector2i.ZERO
var _display_hdr := false
## Frames read back for `capture_async` without waiting (APP-SAVE-STALL), for the tests.
var capture_reads := 0
var _rd_texture: Texture2DRD
## FRAME-HANDOFF: the shared slots' textures by generation, a 4-byte buffer whose read-backs
## say when a Godot frame finished on its GPU, the 1x1 target of the slots' arming copies, the
## generations to forget a frame from now, the self-check's texture and the bytes it and the
## verify mode compare against, and the negative control (slots given back when taken).
var _slot_rids := {}
var _slot_hdr := {}
var _tick := RID()
var _scratch := RID()
var _scratch_hdr := RID()
var _forget_next: Array = []
var _check := RID()
var _check_size := Vector2i.ZERO
var _check_hdr := false
## Keyed by Vector2i(generation, serial): each generation's serials start again at 1.
var _check_bytes := {}
var _verify_bytes := {}
var _early := false
## FRAME-HANDOFF's fault injection (the harnesses'): `CUBARIUM_FRAME_HANDOFF_FAULT=download:N`
## fails the Nth slot frame's GPU-done download as Godot does when it cannot make one; the
## frames that follow must come the CPU way. -1: none.
var _fault_at := -1
var _slot_frames := 0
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
	_world_clicks.view = self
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
	if hdr_output_enabled:
		_apply_hdr_window()


func _exit_tree() -> void:
	_close_frame_log()
	if renderer != null:
		renderer.detach()


## FRAME-HANDOFF: the path frames take ([member frame_path]), chosen once.
func _frame_path() -> String:
	if frame_path == "":
		var asked := OS.get_environment("CUBARIUM_FRAME_HANDOFF").strip_edges().to_lower()
		_rd = RenderingServer.get_rendering_device()
		if _rd == null or asked in ["cpu", "legacy", "off"] or (asked == "" and not frame_handoff):
			frame_path = "cpu"
		elif asked == "verify":
			frame_path = "verify"
		else:
			frame_path = "gpu"
	return frame_path


## The settings file's switch: false keeps frames on the CPU path (read when the renderer
## starts; `CUBARIUM_FRAME_HANDOFF` wins over it).
func set_frame_handoff(on: bool) -> void:
	frame_handoff = on


## FRAME-HANDOFF: ask the renderer to hand a live world's frames over on the GPU. Needs
## Godot on Vulkan with its render thread being this one (the "safe" thread model, the
## project's: the shared slots' textures, the acquires and the GPU-done callbacks are all
## used from here). Any refusal is one log line; frames then come the CPU way.
func _handoff_start() -> void:
	if not renderer.has_method("handoff_enable"):
		handoff_state = "off: this build has no GPU handoff"
	elif RenderingServer.get_current_rendering_driver_name() != "vulkan":
		handoff_state = "off: Godot is not on Vulkan"
	elif not RenderingServer.is_on_render_thread():
		handoff_state = "off: Godot renders on a thread of its own"
	else:
		_early = OS.get_environment("CUBARIUM_FRAME_HANDOFF_EARLY") == "1"
		var why: String = renderer.handoff_enable(
			_rd.get_driver_resource(RenderingDevice.DRIVER_RESOURCE_TOPMOST_OBJECT, RID(), 0),
			_rd.get_driver_resource(RenderingDevice.DRIVER_RESOURCE_PHYSICAL_DEVICE, RID(), 0),
			_rd.get_driver_resource(RenderingDevice.DRIVER_RESOURCE_LOGICAL_DEVICE, RID(), 0),
			_rd.get_driver_resource(RenderingDevice.DRIVER_RESOURCE_COMMAND_QUEUE, RID(), 0),
			_rd.get_driver_resource(RenderingDevice.DRIVER_RESOURCE_QUEUE_FAMILY, RID(), 0),
			frame_path == "verify", HANDOFF_CHECK_FRAMES, _early)
		handoff_state = renderer.handoff_state() if why == "" else "off: " + why
	if handoff_state.begins_with("off"):
		print("WorldView: frames come the CPU way (%s)" % handoff_state)
		return
	_fault_at = fault_frame(OS.get_environment("CUBARIUM_FRAME_HANDOFF_FAULT"))
	var objects_refused := _handoff_objects()
	if objects_refused != "":
		_handoff_fail(objects_refused)
	print("WorldView: frame handoff asked (%s%s): %s" % [frame_path, ", early release" if _early else "",
		JSON.stringify(renderer.handoff_probe())])


## The handoff's own Godot objects on `_rd`: the 4-byte buffer whose download says a frame
## finished on Godot's GPU, and the 1x1 texture each new slot is armed into. "" once both
## exist, else why not (world_view_handoff_gpu_test makes them on a real device).
func _handoff_objects() -> String:
	_tick = _rd.storage_buffer_create(4)
	var fmt := RDTextureFormat.new()
	fmt.format = RenderingDevice.DATA_FORMAT_R8G8B8A8_UNORM
	fmt.width = 1
	fmt.height = 1
	fmt.usage_bits = RenderingDevice.TEXTURE_USAGE_SAMPLING_BIT | RenderingDevice.TEXTURE_USAGE_CAN_COPY_TO_BIT
	_scratch = _rd.texture_create(fmt, RDTextureView.new(), [])
	if not _tick.is_valid() or not _scratch.is_valid():
		return "Godot could not make the handoff's buffer or arming texture"
	return ""


func _ensure_scratch_hdr() -> RID:
	if _scratch_hdr.is_valid() or _rd == null:
		return _scratch_hdr
	var fmt_hdr := RDTextureFormat.new()
	fmt_hdr.format = RenderingDevice.DATA_FORMAT_R16G16B16A16_SFLOAT
	fmt_hdr.width = 1
	fmt_hdr.height = 1
	fmt_hdr.usage_bits = RenderingDevice.TEXTURE_USAGE_SAMPLING_BIT | RenderingDevice.TEXTURE_USAGE_CAN_COPY_TO_BIT
	_scratch_hdr = _rd.texture_create(fmt_hdr, RDTextureView.new(), [])
	return _scratch_hdr


## The fault injection's frame: "download:N" -> N (from 1), anything else -> -1.
static func fault_frame(spec: String) -> int:
	var parts := spec.strip_edges().split(":")
	if parts.size() == 2 and parts[0] == "download" and parts[1].is_valid_int() and int(parts[1]) >= 1:
		return int(parts[1])
	return -1


## FRAME-HANDOFF: something on Godot's side failed: the handoff goes off for good (one log
## line, from the renderer), frames come the CPU way from the next one on, and the slots whose
## release can no longer be confirmed stay Godot's (the renderer never writes them again).
func _handoff_fail(why: String) -> void:
	if renderer != null:
		renderer.handoff_disable(why)
		handoff_state = renderer.handoff_state()


## Ask Godot to call `done` once the frame being recorded has finished on its GPU (a 4-byte
## download, the callback after Godot waited on that frame's fence); false when it would not
## (the fault injection fails the Nth slot frame's).
func _when_done(done: Callable, slot_frame := false) -> bool:
	if slot_frame and _slot_frames == _fault_at:
		print("WorldView: frame handoff fault injected: slot frame %d's download fails" % _slot_frames)
		return false
	return _rd.buffer_get_data_async(_tick, done, 0, 4) == OK


## FRAME-HANDOFF, each frame before the take: wrap and arm a generation of slots the
## renderer made, free the textures of retired ones (and forget them a frame later).
func _handoff_service() -> void:
	for gen in _forget_next:
		if not _when_done(_handoff_forgotten.bind(gen)):
			# Never confirmed: Godot's side of it stays until the renderer goes.
			_handoff_fail("could not ask when generation %d's textures were done with" % gen)
	_forget_next = []
	var s: Dictionary = renderer.handoff_service()
	if s.has("failed"):
		print("WorldView: frame handoff off, frames come the CPU way: " + str(s["failed"]))
	if s.has("import_gen"):
		var gen := int(s["import_gen"])
		var gen_hdr := bool(s.get("hdr", false))
		var rd_fmt := RenderingDevice.DATA_FORMAT_R16G16B16A16_SFLOAT if gen_hdr else RenderingDevice.DATA_FORMAT_R8G8B8A8_UNORM
		var scratch := _ensure_scratch_hdr() if gen_hdr else _scratch
		var usage := (RenderingDevice.TEXTURE_USAGE_SAMPLING_BIT | RenderingDevice.TEXTURE_USAGE_CAN_COPY_FROM_BIT
			| RenderingDevice.TEXTURE_USAGE_CAN_COPY_TO_BIT)
		var rids: Array[RID] = []
		var ok := scratch.is_valid()
		for image in s["images"]:
			if not ok:
				break
			var rid := _rd.texture_create_from_extension(RenderingDevice.TEXTURE_TYPE_2D,
				rd_fmt, RenderingDevice.TEXTURE_SAMPLES_1, usage, image,
				int(s["width"]), int(s["height"]), 1, 1, 1)
			if not rid.is_valid():
				ok = false
				break
			rids.append(rid)
			# Godot's tracker meets the image here, while the renderer may not write it yet:
			# cleared (from UNDEFINED), then copied from, so it holds it in
			# TRANSFER_SRC_OPTIMAL from now on, the layout the renderer's copies leave it in.
			ok = (_rd.texture_clear(rid, Color(0, 0, 0, 0), 0, 1, 0, 1) == OK
				and _rd.texture_copy(rid, scratch, Vector3.ZERO, Vector3.ZERO, Vector3(1, 1, 1), 0, 0, 0, 0) == OK)
		ok = ok and _when_done(_handoff_armed.bind(gen))
		if not ok:
			# Never armed: the renderer never writes these, and they go with the renderer.
			for r in rids:
				_rd.free_rid(r)
			renderer.handoff_armed(gen, false)
		else:
			_slot_rids[gen] = rids
			_slot_hdr[gen] = gen_hdr
	for gen in s.get("retire", []):
		for rid in _slot_rids.get(gen, []):
			_rd.free_rid(rid)
		_slot_rids.erase(gen)
		_slot_hdr.erase(gen)
		_forget_next.append(gen)
	handoff_state = renderer.handoff_state()


## The arming frame of generation `gen` finished on Godot's GPU (the callbacks below all run
## once Godot has waited on the fence of the frame that asked for them).
func _handoff_armed(_data: PackedByteArray, gen: int) -> void:
	if renderer != null:
		renderer.handoff_armed(gen, true)


func _handoff_forgotten(_data: PackedByteArray, gen: int) -> void:
	if renderer != null:
		renderer.handoff_forget(gen)


## The frame that copied `slot` finished on Godot's GPU: the renderer may write it again.
func _handoff_done(_data: PackedByteArray, gen: int, slot: int, serial: int) -> void:
	if renderer != null:
		renderer.handoff_release(gen, slot, serial)


## The self-check: a slot as Godot's copy left it, against the same frame read back. Any
## difference turns the handoff off (the renderer logs it once).
func _checked(data: PackedByteArray, gen: int, serial: int) -> void:
	var key := Vector2i(gen, serial)
	var want = _check_bytes.get(key)
	_check_bytes.erase(key)
	if want == null or renderer == null:
		return
	renderer.handoff_checked(data == want)


## The verify mode: the texture as the copy left it, against the same frame read back.
func _verified(data: PackedByteArray, gen: int, serial: int) -> void:
	var key := Vector2i(gen, serial)
	var want = _verify_bytes.get(key)
	_verify_bytes.erase(key)
	if want == null:
		return
	if data == want:
		verify_same += 1
	else:
		verify_differ += 1
		if verify_first_differ.size() < 8:
			verify_first_differ.append(key)


## A texture of `w` x `h` the slots are copied into: the one this view draws (Texture2DRD,
## sampled as an ImageTexture of FORMAT_RGBA8 is: R8G8B8A8_UNORM with its sRGB view), or the
## self-check's. Made again when the size changes (RenderingDevice frees the old one once the
## frames using it are done); an invalid RID when it cannot be, and then the old one stays.
func _rd_target(old: RID, old_size: Vector2i, old_hdr: bool, w: int, h: int, hdr: bool) -> RID:
	if old.is_valid() and old_size == Vector2i(w, h) and old_hdr == hdr:
		return old
	var fmt := RDTextureFormat.new()
	fmt.format = RenderingDevice.DATA_FORMAT_R16G16B16A16_SFLOAT if hdr else RenderingDevice.DATA_FORMAT_R8G8B8A8_UNORM
	fmt.width = w
	fmt.height = h
	fmt.usage_bits = (RenderingDevice.TEXTURE_USAGE_SAMPLING_BIT | RenderingDevice.TEXTURE_USAGE_CAN_UPDATE_BIT
		| RenderingDevice.TEXTURE_USAGE_CAN_COPY_TO_BIT | RenderingDevice.TEXTURE_USAGE_CAN_COPY_FROM_BIT)
	if not hdr:
		fmt.add_shareable_format(RenderingDevice.DATA_FORMAT_R8G8B8A8_UNORM)
		fmt.add_shareable_format(RenderingDevice.DATA_FORMAT_R8G8B8A8_SRGB)
	var made := _rd.texture_create(fmt, RDTextureView.new(), [])
	if not made.is_valid():
		return RID()
	if old.is_valid():
		if _rd_texture != null and _rd_texture.texture_rd_rid == old:
			_rd_texture.texture_rd_rid = made
		_rd.free_rid(old)
	return made


## False (nothing changed) when the texture of the new size/format cannot be made.
func _ensure_display(w: int, h: int, hdr: bool) -> bool:
	var made := _rd_target(_display, _display_size, _display_hdr, w, h, hdr)
	if not made.is_valid():
		return false
	_display = made
	_display_size = Vector2i(w, h)
	_display_hdr = hdr
	if _rd_texture == null:
		_rd_texture = Texture2DRD.new()
	if _rd_texture.texture_rd_rid != _display:
		_rd_texture.texture_rd_rid = _display
	_texture = _rd_texture
	return true


## FRAME-HANDOFF: a frame in a shared slot, finished on the renderer's GPU and acquired on
## Godot's queue: copied on Godot's GPU in this frame into the texture this view draws (true),
## or, while the self-check runs, into the check texture only and compared with its bytes,
## which are what is shown (false: the CPU path draws them). False too for frames with no slot.
## Any failure on the way (no texture for the slot, a texture or copy Godot refuses, a download
## it will not make) turns the handoff off: a frame with bytes is then drawn from them (false),
## one without keeps the last picture (true). The slot is given back only by the GPU-done
## callback of this frame, which also covers the acquire; with none, it stays Godot's.
func _handoff_upload(f: Dictionary, w: int, h: int) -> bool:
	if not f.has("slot"):
		return false
	var gen := int(f["slot_gen"])
	var slot := int(f["slot"])
	var serial := int(f["slot_serial"])
	var key := Vector2i(gen, serial)
	var has_bytes := f.has("rgba")
	var hdr := bool(f.get("hdr", false))
	var rids: Array = _slot_rids.get(gen, [])
	var slot_hdr := bool(_slot_hdr.get(gen, false))
	var check := bool(f.get("check", false))
	var why := ""
	var shown := false
	_slot_frames += 1
	if slot >= rids.size():
		why = "a frame came in a slot the view has no texture for"
	elif slot_hdr != hdr:
		why = "a frame's HDR format did not match its handoff generation"
	elif check:
		var target := _rd_target(_check, _check_size, _check_hdr, w, h, hdr)
		if not target.is_valid():
			why = "Godot could not make the self-check's texture"
		else:
			_check = target
			_check_size = Vector2i(w, h)
			_check_hdr = hdr
			if _rd.texture_copy(rids[slot], _check, Vector3.ZERO, Vector3.ZERO, Vector3(w, h, 1), 0, 0, 0, 0) != OK:
				why = "Godot refused the self-check's copy"
			else:
				_check_bytes[key] = f["rgba"]
				if _rd.texture_get_data_async(_check, 0, _checked.bind(gen, serial)) != OK:
					_check_bytes.erase(key)
					why = "Godot refused the self-check's download"
	elif not _ensure_display(w, h, hdr):
		why = "Godot could not make the view's texture"
	elif _rd.texture_copy(rids[slot], _display, Vector3.ZERO, Vector3.ZERO, Vector3(w, h, 1), 0, 0, 0, 0) != OK:
		why = "Godot refused the copy into the view's texture"
	else:
		shown = true
		if has_bytes:
			_verify_bytes[key] = f["rgba"]
			if _rd.texture_get_data_async(_display, 0, _verified.bind(gen, serial)) != OK:
				_verify_bytes.erase(key)
				why = "Godot refused the verify mode's download"
	# The acquire went on Godot's queue for this frame whatever was recorded after it: the slot
	# is the renderer's again only once a frame from now on has finished on Godot's GPU.
	if not _early and not _when_done(_handoff_done.bind(gen, slot, serial), true) and why == "":
		why = "Godot will not say when frame %d's copy finished" % serial
	if why != "":
		_handoff_fail(why)
	if shown:
		handoff_frames += 1
		last_frame_path = "gpu"
		_image = null
		return true
	return not has_bytes


## The newest frame as an Image (null before one): the CPU path keeps it; the GPU texture's
## is read back here, once per frame asked for (captures only: it waits on the GPU).
func frame_image() -> Image:
	if _image == null and _texture != null and _texture == _rd_texture:
		_image = _rd_texture.get_image()
	return _image


# --- the contract --------------------------------------------------------------------------

func attach(p_session) -> void:
	_world_clicks.drop()
	session = p_session
	_static = false
	_pending = ["live", p_session]


func detach() -> void:
	_world_clicks.drop()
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


## `keep_pose`: a loaded world opening at its saved camera pose (`open_at`): the free camera is
## left as the renderer frames the new world, which is at that pose (or framed as ever, when the
## pose does not fit), not framed again here.
func reset_framing(keep_pose := false) -> void:
	_map_pending = not _map_info.is_empty()
	drone = false
	drone_third = false
	drone_velocity = Vector3.ZERO
	if free_camera and renderer != null and not keep_pose:
		renderer.free_reset()
	stop_follow()
	_zoom_anchor_active = false
	_zoom = ZOOM_MIN
	_zoom_to = ZOOM_MIN
	_center = Vector2(baseline_size) * 0.5
	_center_to = _center
	_apply_pan()


## CAM-POSE: the regular (orbit) camera's pose to keep with a save (`WorldRenderer.
## free_orbit_pose`: focus, yaw, pitch, zoom, slice; the drone view's as it would be on leaving
## it); {} without the free camera's frames, or in the locked or orthographic view.
func orbit_pose() -> Dictionary:
	if renderer == null or not free_camera or not renderer.has_method("free_orbit_pose"):
		return {}
	return renderer.free_orbit_pose()


## CAM-POSE: the next world installed opens at `pose` (a loaded save's, ui/save_camera.gd), its
## first frame already there; {} drops one not yet taken. Asked before the load is sent. Whether
## the renderer took it (kept for a renderer not started yet).
func open_at(pose: Dictionary) -> bool:
	if renderer == null:
		_opening = null if pose.is_empty() else pose
		return _opening != null
	_opening = null
	if not renderer.has_method("free_open_at"):
		return false
	return renderer.free_open_at(pose)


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
	if bool(camera.get("locked", false)):
		# APP-LOCKED-ORTHO: a locked view keeps its side and tilt, its picture as tall as the
		# perspective overview's at the focus (35° field of view).
		renderer.free_set_focus(Vector3(w * 0.5, h * 0.5, d * 0.5))
		var tall := 2.0 * distance * tan(deg_to_rad(35.0 * 0.5))
		renderer.free_zoom(tall / maxf(float(camera["zoom"]), 0.001))
		_map_pending = false
		_map_applied_frame = frames_shown
		return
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


func set_fine_enabled(enabled: bool) -> void:
	fine_override = enabled
	if renderer != null:
		renderer.set_fine_enabled(enabled)


func set_fine_detail(detail: String) -> void:
	fine_detail_override = detail
	if renderer != null:
		renderer.set_fine_detail(detail)


func fine_detail() -> String:
	if fine_detail_override != "":
		return fine_detail_override
	return renderer.fine_detail() if renderer != null else "normal"


func set_antialiasing(choice: String) -> void:
	if choice in ["off", "smooth", "four_samples"]:
		antialiasing_override = choice
		if renderer != null:
			renderer.set_antialiasing(choice)


func antialiasing() -> String:
	if antialiasing_override != "":
		return antialiasing_override
	return renderer.antialiasing() if renderer != null else "smooth"


func set_render_scale(choice: int) -> void:
	if choice in [100, 67, 50]:
		render_scale_override = choice
		if renderer != null:
			renderer.set_render_scale(choice)


func render_scale() -> int:
	if render_scale_override != 0:
		return render_scale_override
	return renderer.render_scale() if renderer != null else 100
func set_vine_fine(enabled: bool) -> void:
	vine_fine_override = enabled
	if renderer != null:
		renderer.set_vine_fine(enabled)


func vine_fine() -> bool:
	if vine_fine_override != null:
		return bool(vine_fine_override)
	return renderer.vine_fine() if renderer != null else true


func set_sun_shadows(choice: String) -> void:
	if choice in ["map", "traced"]:
		sun_shadows_override = choice
		if renderer != null:
			renderer.set_sun_shadows(choice)


func sun_shadows() -> String:
	if sun_shadows_override != "":
		return sun_shadows_override
	return renderer.sun_shadows() if renderer != null else "map"


## HDR-OUTPUT: toggle linear Rgba16Float HDR display output (Godot 4.7 Wayland HDR output +
## `use_hdr_2d` + float hand-off + HDR tone-step knobs). Off by default; SDR is untouched when off.
func set_hdr_output(enabled: bool, paper_white_nits := -1.0, peak_nits := -1.0) -> void:
	hdr_output_enabled = enabled
	if paper_white_nits > 0.0:
		hdr_paper_white_nits = paper_white_nits
	if peak_nits > 0.0:
		hdr_peak_nits = peak_nits
	_hdr_override = true
	_apply_hdr_window()
	if renderer != null and renderer.has_method("set_hdr_output"):
		renderer.set_hdr_output(hdr_output_enabled, hdr_paper_white_nits, hdr_peak_nits)


func hdr_output() -> Dictionary:
	if renderer != null and renderer.has_method("hdr_output"):
		return renderer.hdr_output()
	var pw := maxf(hdr_paper_white_nits, 1.0)
	var peak := maxf(hdr_peak_nits, pw)
	return {
		"enabled": hdr_output_enabled,
		"paper_white_nits": pw,
		"peak_nits": peak,
		"peak_linear": maxf(peak / pw, 1.0),
	}


## HDR-OUTPUT: query Godot 4.7's active window/Wayland HDR display state.
func hdr_display_info() -> Dictionary:
	var info := {
		"supported": false,
		"requested": false,
		"enabled": false,
		"use_hdr_2d": false,
		"max_linear": 1.0,
		"reference_luminance": 0.0,
		"max_luminance": 0.0,
	}
	if not is_inside_tree():
		return info
	var vp := get_viewport()
	if vp != null:
		info["use_hdr_2d"] = vp.use_hdr_2d
	var win := get_window()
	if win == null:
		return info
	var wid := win.get_window_id()
	if DisplayServer.has_method("window_is_hdr_output_supported"):
		info["supported"] = bool(DisplayServer.call("window_is_hdr_output_supported", wid))
	if DisplayServer.has_method("window_is_hdr_output_requested"):
		info["requested"] = bool(DisplayServer.call("window_is_hdr_output_requested", wid))
	if DisplayServer.has_method("window_is_hdr_output_enabled"):
		info["enabled"] = bool(DisplayServer.call("window_is_hdr_output_enabled", wid))
	if win.has_method("get_output_max_linear_value"):
		info["max_linear"] = float(win.call("get_output_max_linear_value"))
	elif DisplayServer.has_method("window_get_output_max_linear_value"):
		info["max_linear"] = float(DisplayServer.call("window_get_output_max_linear_value", wid))
	if DisplayServer.has_method("window_get_hdr_output_current_reference_luminance"):
		info["reference_luminance"] = float(DisplayServer.call("window_get_hdr_output_current_reference_luminance", wid))
	if DisplayServer.has_method("window_get_hdr_output_current_max_luminance"):
		info["max_luminance"] = float(DisplayServer.call("window_get_hdr_output_current_max_luminance", wid))
	return info


func _apply_hdr_window() -> void:
	if not is_inside_tree():
		return
	if not hdr_output_enabled and not _hdr_window_applied:
		return
	var vp := get_viewport()
	if vp != null:
		vp.use_hdr_2d = hdr_output_enabled
	var win := get_window()
	if win != null:
		if "hdr_output_requested" in win:
			win.set("hdr_output_requested", hdr_output_enabled)
		elif DisplayServer.has_method("window_request_hdr_output"):
			DisplayServer.call("window_request_hdr_output", hdr_output_enabled, win.get_window_id())
	_hdr_window_applied = hdr_output_enabled


func set_fine_animal_draw(draw: String) -> void:
	fine_draw_override = draw
	if renderer != null:
		renderer.set_fine_animal_draw(draw)


func fine_animal_draw() -> String:
	if fine_draw_override != "":
		return fine_draw_override
	return renderer.fine_animal_draw() if renderer != null else "skin"


func fine_enabled() -> bool:
	if fine_override != null:
		return bool(fine_override)
	return renderer.fine_enabled() if renderer != null else false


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


## PLAN-VIEW: the render core's plan view mode (the colony HUD's plan view turns it on and off),
## its treatment ("minimal", "volumetric" or "solid") and its white highlight cells; kept and
## applied when the renderer starts.
func set_plan_mode(on: bool) -> void:
	plan_mode = on
	if renderer != null and renderer.has_method("set_plan_mode"):
		renderer.set_plan_mode(on)


func set_plan_treatment(treatment: String) -> String:
	plan_treatment = treatment
	if renderer != null and renderer.has_method("set_plan_treatment"):
		return renderer.set_plan_treatment(treatment)
	return ""


func set_plan_highlight(cells: Array[Vector3i]) -> void:
	plan_highlight = cells
	if renderer != null and renderer.has_method("set_plan_highlight"):
		renderer.set_plan_highlight(cells)


## SHADE-LIVE: the solid treatment's share (0 to 1, clamped) of the volumetric shading, for this
## session (not saved: the lasting value is `[plan.solid] volumetric_shading` or the preset);
## kept and applied when the renderer starts. An extension without it ignores it.
func set_plan_solid_shading(share: float) -> void:
	plan_solid_share = clampf(share, 0.0, 1.0)
	if renderer != null and renderer.has_method("set_plan_solid_shading"):
		renderer.set_plan_solid_shading(plan_solid_share)


## The share the renderer is drawing with (set, configured or the preset's); before the
## renderer starts, the one asked for (−1 none); −1 with an extension without it.
func plan_solid_shading() -> float:
	if renderer == null:
		return plan_solid_share
	if not renderer.has_method("get_plan_solid_shading"):
		return -1.0
	var share: float = renderer.get_plan_solid_shading()
	return share if share >= 0.0 else plan_solid_share


## MODELS-WORLD: subject `subject`'s ("store", "workbench", "rack", "latrine", "beacon")
## building model is candidate `model` from now on, for this session (not saved: the lasting
## choice is `[render.buildings]`); kept and applied when the renderer starts. "" when taken,
## else why not; an extension without it ignores it.
func set_building_model(subject: String, model: String) -> String:
	building_models[subject] = model
	if renderer != null and renderer.has_method("set_building_model"):
		return renderer.set_building_model(subject, model)
	return ""


## The candidate `subject` draws ("" before the renderer starts unless one was asked for, or
## with an extension without it).
func building_model(subject: String) -> String:
	if renderer != null and renderer.has_method("building_model"):
		return renderer.building_model(subject)
	return String(building_models.get(subject, ""))


## Subject `subject`'s candidates in order (empty before the renderer starts or without it).
func building_candidates(subject: String) -> PackedStringArray:
	if renderer != null and renderer.has_method("building_candidates"):
		return renderer.building_candidates(subject)
	return PackedStringArray()


func _apply_plan() -> void:
	if not renderer.has_method("set_plan_mode"):
		return
	if plan_solid_share >= 0.0 and renderer.has_method("set_plan_solid_shading"):
		renderer.set_plan_solid_shading(plan_solid_share)
	if plan_treatment != "":
		renderer.set_plan_treatment(plan_treatment)
	renderer.set_plan_highlight(plan_highlight)
	renderer.set_plan_mode(plan_mode)
	if renderer.has_method("set_building_model"):
		for subject in building_models:
			renderer.set_building_model(subject, building_models[subject])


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
	if id >= 0:
		set_drone(false)
	following = id
	if free_camera and renderer != null:
		renderer.free_follow(id)


func stop_follow() -> void:
	following = -1
	if free_camera and renderer != null:
		renderer.free_follow(-1)


## Draw through the render core (true) or the fixed view (false). A torus or a live view
## using `set_core_only` refuses `false`; its camera is locked or freed instead
## ([method set_camera_locked]).
func set_free_camera(on: bool) -> void:
	if not on and free_only():
		on = true
	if not on:
		_world_clicks.drop()
	_end_orbit()
	free_camera = on
	if renderer != null:
		_apply_free()
	material = null if free_camera or frame_free else _material
	queue_redraw()


## Whether the world shown has no fixed view (a torus, or a renderer using `set_core_only`).
func free_only() -> bool:
	return renderer != null and renderer.has_method("free_only") and renderer.free_only()


## APP-LOCKED-ORTHO: lock the camera (orthographic, the cardinal side nearest where it looks,
## at the fixed view's elevation) or free it where it looks (the Settings page's Fixed Camera,
## through the shell). Kept for every world after.
func set_camera_locked(on: bool) -> void:
	if on:
		set_drone(false)
	camera_locked = on
	_end_orbit()
	if free_camera and renderer != null and renderer.has_method("free_set_locked"):
		renderer.free_set_locked(on)


## DRONE: fly the free camera like a drone (true) or orbit it as ever. Refused while locked,
## orthographic or before the first free frame. Returns whether it is now as asked.
func set_drone(on: bool) -> bool:
	if on == drone:
		return true
	if not (free_camera and renderer != null and renderer.has_method("free_set_drone")):
		return not on
	if on and locked_view():
		return false
	_end_orbit()
	if not renderer.free_set_drone(on):
		return false
	drone = on
	drone_third = false
	drone_velocity = Vector3.ZERO
	_drone_held_s = 0.0
	if on:
		stop_follow()
	return true


## DRONE-THIRD: see the drone from behind (true) or fly in first person. Only while flying;
## returns whether the view is now as asked.
func set_drone_third(on: bool) -> bool:
	if on == drone_third:
		return true
	if not drone or renderer == null or not renderer.has_method("free_set_third"):
		return not on
	if not renderer.free_set_third(on):
		return false
	drone_third = on
	if on:
		if drone_face == null:
			drone_face = DroneFace.new(renderer.drone_face_size())
		renderer.set_drone_face(drone_face.image)
	return true


## Whether the free camera is drawn locked: asked so, by a renderer that has the locked view.
func locked_view() -> bool:
	return free_camera and camera_locked and renderer != null and renderer.has_method("free_set_locked")


func _apply_free() -> void:
	renderer.set_free(free_camera)
	if free_camera:
		if renderer.has_method("free_set_locked"):
			renderer.free_set_locked(camera_locked)
		renderer.free_set_size(Vector2i(size))
		renderer.free_follow(following)
		if free_stream != FREE_STREAM_DEFAULT:
			renderer.free_set_stream(free_stream)


## The latest frame as framed now (its turn round the ring included), fitted into `size`
## with black bars, without anything drawn over the view. It waits on the GPU for the frame's
## bytes where only Godot's GPU has them (`frame_image`): the app's saves use `capture_async`.
func capture(target_size: Vector2i) -> Image:
	return _capture_from(_capture_plan(target_size), frame_image())


## `capture` without waiting on the GPU (APP-SAVE-STALL): the framing is taken now, and `done`
## is called with the Image once the frame's bytes are on the CPU: at once where they already
## are (the CPU path, or a frame read back already), else when Godot's GPU has finished the
## frame and handed its texture back (`texture_get_data_async`, a frame or two later). Where
## Godot refuses that, the frame is read back the waiting way. `done` gets null when there is
## no frame to read.
func capture_async(target_size: Vector2i, done: Callable) -> void:
	var plan := _capture_plan(target_size)
	if _image != null or _texture == null or _texture != _rd_texture or _rd == null \
			or not _rd_texture.texture_rd_rid.is_valid():
		done.call(_capture_or_null(plan, frame_image()))
		return
	var rid := _rd_texture.texture_rd_rid
	# Static, so it is safe to call after this view is freed (a quit), with `done` checked.
	var arrived := WorldView._capture_arrived.bind(_display_size.x, _display_size.y, plan, done, _display_hdr)
	capture_reads += 1
	if _rd.texture_get_data_async(rid, 0, arrived) != OK:
		capture_reads -= 1
		done.call(_capture_or_null(plan, frame_image()))


## `capture_async` for a save (SAVE-BACKDROP): `done(thumb, backdrop)` gets the thumbnail of
## `target_size` and, from the same frame, the makings of the save's larger picture
## (`backdrop_source`; {} with no frame), at most `backdrop_width` across. The frame is read back
## once, as `capture_async` reads it; the backdrop is made from it later, off the app's thread
## (save_files.gd `backdrop_bytes`). The frame handed over is the save's own: the view never
## draws a later frame into it (`_image_lent`), so both pictures are of the one moment.
func capture_pair_async(target_size: Vector2i, done: Callable, backdrop_width := 1280) -> void:
	var plan := _capture_plan(target_size)
	if _image != null or _texture == null or _texture != _rd_texture or _rd == null \
			or not _rd_texture.texture_rd_rid.is_valid():
		_pair_now(plan, done, backdrop_width)
		return
	var rid := _rd_texture.texture_rd_rid
	var backdrop_plan := _backdrop_plan(backdrop_width, _display_size.x)
	var arrived := WorldView._pair_arrived.bind(_display_size.x, _display_size.y, plan, backdrop_plan, done, _display_hdr)
	capture_reads += 1
	if _rd.texture_get_data_async(rid, 0, arrived) != OK:
		capture_reads -= 1
		_pair_now(plan, done, backdrop_width)


## `capture_pair_async` from the frame the view holds: the thumbnail at once, and the frame lent
## to the backdrop (the next CPU frame goes into a fresh Image).
func _pair_now(plan: Dictionary, done: Callable, backdrop_width: int) -> void:
	var frame := frame_image()
	var source := {}
	if frame != null and not frame.is_empty():
		source = backdrop_source(_backdrop_plan(backdrop_width, frame.get_width()), frame)
		if frame == _image and not source.is_empty():
			_image_lent = true
	done.call(_capture_or_null(plan, frame), source)


## How the backdrop is taken from a frame: the free camera's frame is the whole view, so the
## frame itself ({"aspect"}: the view's width over its height, which the frame is drawn
## stretched to; scaled down with Lanczos off the app's thread); any other framing is copied as
## `capture` copies it ({"plan"}), at the view's shape and at most `width` across (the plan is
## made here, on the app's thread: one column and row each, so it is kept to the backdrop's size).
## Never wider than the frame (`frame_width`) it is made from: `width` is a ceiling, and a small
## frame is never scaled up to it.
func _backdrop_plan(width: int, frame_width: int) -> Dictionary:
	if size.x <= 0.0 or size.y <= 0.0 or frame_width <= 0:
		return {}
	if frame_free:
		return {"aspect": size.x / size.y}
	var w := mini(mini(maxi(width, 1), maxi(int(size.x), 1)), frame_width)
	return {"plan": _capture_plan(Vector2i(w, maxi(roundi(w * size.y / size.x), 1)))}


## The makings of a save's backdrop from `frame` (save_files.gd `backdrop_bytes` makes the
## picture): {"frame", and the `_backdrop_plan` keys}; {} with no frame.
static func backdrop_source(backdrop_plan: Dictionary, frame: Image) -> Dictionary:
	if frame == null or frame.is_empty() or backdrop_plan.is_empty():
		return {}
	var src := backdrop_plan.duplicate()
	src["frame"] = frame
	return src


## A `capture_pair_async` readback has come back: as `_capture_arrived`, with the backdrop's
## makings from the same frame ({} when the readback failed).
static func _pair_arrived(data: PackedByteArray, w: int, h: int, plan: Dictionary, backdrop_plan: Dictionary, done: Callable, hdr := false) -> void:
	if not done.is_valid():
		return
	var bpp := 8 if hdr else 4
	if data.size() != w * h * bpp:
		done.call(null, {})
		return
	var fmt := Image.FORMAT_RGBAH if hdr else Image.FORMAT_RGBA8
	var frame := Image.create_from_data(w, h, false, fmt, data)
	done.call(_capture_from(plan, frame), backdrop_source(backdrop_plan, frame))


## The plan's picture from `image`, or null with no frame to take it from: a capture that
## failed hands on nothing, so a save keeps the thumbnail it has rather than a black one.
static func _capture_or_null(plan: Dictionary, image: Image) -> Image:
	if image == null or image.is_empty():
		return null
	return _capture_from(plan, image)


## A `capture_async` readback has come back: `done` gets the plan's picture, or null when the
## readback failed or brought the wrong number of bytes (the save keeps the thumbnail it has
## rather than a black one). Nothing when `done`'s owner has been freed: the readback can come
## back after the shell and this view went (REVIEW-APP-FIX).
static func _capture_arrived(data: PackedByteArray, w: int, h: int, plan: Dictionary, done: Callable, hdr := false) -> void:
	if not done.is_valid():
		return
	var bpp := 8 if hdr else 4
	if data.size() != w * h * bpp:
		done.call(null)
		return
	var fmt := Image.FORMAT_RGBAH if hdr else Image.FORMAT_RGBA8
	done.call(_capture_from(plan, Image.create_from_data(w, h, false, fmt, data)))


## Where a capture of `target_size` takes its pixels from: the picture's size `fit` and
## `origin` in the black-barred Image, and the frame column of each of its columns (`cols`) and
## the frame row of each of its rows (`rows`), -1 where it shows nothing. `_screen_to_frame` is
## separable (`_frame_axes`), so these two lists say where every pixel comes from.
func _capture_plan(target_size: Vector2i) -> Dictionary:
	var plan := {"size": Vector2i(maxi(target_size.x, 1), maxi(target_size.y, 1)),
		"origin": Vector2i.ZERO, "cols": PackedInt32Array(), "rows": PackedInt32Array()}
	if size.x <= 0.0 or size.y <= 0.0:
		return plan
	var scale := minf(float(target_size.x) / size.x, float(target_size.y) / size.y)
	var fit := Vector2i(maxi(1, int(size.x * scale)), maxi(1, int(size.y * scale)))
	plan["origin"] = (target_size - fit) / 2
	var cols := PackedInt32Array()
	cols.resize(fit.x)
	for x in fit.x:
		var at: Array = _frame_axes(Vector2((x + 0.5) * size.x / fit.x, 0.0))
		cols[x] = int(at[0].x) if at[1] else -1
	var rows := PackedInt32Array()
	rows.resize(fit.y)
	for y in fit.y:
		var at: Array = _frame_axes(Vector2(0.0, (y + 0.5) * size.y / fit.y))
		rows[y] = int(at[0].y) if at[2] else -1
	plan["cols"] = cols
	plan["rows"] = rows
	return plan


## The plan's picture taken from `image` (a frame) in bulk: its rows copied whole into a
## strip, then each of its columns from the strip, one blit per row and column (no per-pixel
## script work). Black where the picture shows nothing, and all black with no frame.
static func _capture_from(plan: Dictionary, image: Image) -> Image:
	var out_size: Vector2i = plan["size"]
	var out := Image.create_empty(out_size.x, out_size.y, false, Image.FORMAT_RGBA8)
	out.fill(Color.BLACK)
	var cols: PackedInt32Array = plan["cols"]
	var rows: PackedInt32Array = plan["rows"]
	if image == null or image.is_empty() or cols.is_empty():
		return out
	if image.get_format() != Image.FORMAT_RGBA8:
		image = image.duplicate()
		if image.get_format() == Image.FORMAT_RGBAH:
			image.linear_to_srgb()
		image.convert(Image.FORMAT_RGBA8)
	var width := image.get_width()
	var strip := Image.create_empty(width, rows.size(), false, Image.FORMAT_RGBA8)
	strip.fill(Color.BLACK)
	for y in rows.size():
		if rows[y] >= 0 and rows[y] < image.get_height():
			strip.blit_rect(image, Rect2i(0, rows[y], width, 1), Vector2i(0, y))
	var origin: Vector2i = plan["origin"]
	for x in cols.size():
		if cols[x] >= 0 and cols[x] < width:
			out.blit_rect(strip, Rect2i(cols[x], 0, 1, rows.size()), origin + Vector2i(x, 0))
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
	_last_took = false
	_last_frame_path = ""
	_last_take_ms = 0.0
	_last_upload_ms = 0.0
	_last_handoff_service_ms = 0.0
	_last_handoff_upload_ms = 0.0
	_last_cpu_upload_ms = 0.0
	if not _pending.is_empty() and size.x >= 1.0 and size.y >= 1.0:
		_begin()
	if renderer != null:
		if _tick.is_valid():
			var servicing := Time.get_ticks_usec()
			_handoff_service()
			_last_handoff_service_ms = (Time.get_ticks_usec() - servicing) / 1000.0
		_take_frame()
		_log_video_memory()
	_input_pan(delta)
	_follow()
	if _wheel_at.x >= 0.0:
		_wheel_quiet_s += delta
		if _wheel_quiet_s >= ZOOM_ANCHOR_QUIET_S:
			_wheel_end()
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
		# ORBIT-PIVOT: an orbit drag keeps the pick at its press pixel (the surface it turns about).
		var at := _orbit_at if _orbiting else (_screen_to_picture(_mouse) if inside else Vector2(-1, -1))
		# Keep probing a left press until it actually becomes a pan.
		if _dragging and not _drag_moved and not _orbiting:
			at = _screen_to_picture(_press_at)
		if _world_clicks.waiting():
			if _input_allowed():
				_world_clicks.tick(delta)
			else:
				_world_clicks.drop()
		# PLAN-VIEW: a click waiting for its own pixel's pick keeps the pick there.
		if _pick_hold.x >= 0.0:
			at = _pick_hold
		renderer.free_set_pointer(at, PICK_MIN_PX * 0.5)
	if _mouse.x >= 0.0 and input_enabled and not _dragging and not _orbiting:
		_hover(_mouse)
	_process_ms = (Time.get_ticks_usec() - started) / 1000.0
	if _frame_log != null:
		_write_frame_log(delta)
	if _world_fps_on and renderer != null and not _static:
		_print_world_fps()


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
		# A load queued before this first frame will give the renderer its world through
		# the session hook. At the menu and for previews, warm the config immediately.
		var loading: bool = what[0] == "live" and what[1].status().get("loading", false)
		var refused: String = renderer.start(cfg, root, Vector2i(size), FPS, loading)
		if refused != "":
			push_error("WorldView: no renderer (%s)" % refused)
			_refused = refused
			renderer = null
			return
		if highlighted >= 0:
			renderer.set_highlight(highlighted)
		_apply_plan()
		_apply_motion()
		_apply_particles()
		if fine_override != null:
			renderer.set_fine_enabled(bool(fine_override))
		if fine_detail_override != "":
			renderer.set_fine_detail(fine_detail_override)
		if antialiasing_override != "":
			renderer.set_antialiasing(antialiasing_override)
		if render_scale_override != 0:
			renderer.set_render_scale(render_scale_override)
		if vine_fine_override != null:
			renderer.set_vine_fine(bool(vine_fine_override))
		if sun_shadows_override != "":
			renderer.set_sun_shadows(sun_shadows_override)
		if fine_draw_override != "":
			renderer.set_fine_animal_draw(fine_draw_override)
		if renderer.has_method("set_hdr_output"):
			if _hdr_override:
				renderer.set_hdr_output(hdr_output_enabled, hdr_paper_white_nits, hdr_peak_nits)
			elif renderer.has_method("hdr_output"):
				var cfg_hdr: Dictionary = renderer.hdr_output()
				if bool(cfg_hdr.get("enabled", false)):
					hdr_output_enabled = true
					hdr_paper_white_nits = float(cfg_hdr.get("paper_white_nits", hdr_paper_white_nits))
					hdr_peak_nits = float(cfg_hdr.get("peak_nits", hdr_peak_nits))
					_apply_hdr_window()
		if free_camera:
			_apply_free()
		# FRAME-HANDOFF: a live world's view (any view under CUBARIUM_FRAME_HANDOFF_ALL=1: a
		# candidate's stills, for the byte comparisons). Thumbnails and candidates keep the
		# CPU path: they are small, short-lived, and a handoff's slots cost VRAM per view.
		var any_view := OS.get_environment("CUBARIUM_FRAME_HANDOFF_ALL") == "1"
		if _frame_path() != "cpu" and (what[0] == "live" or any_view):
			_handoff_start()
	var lighting_refused: String = renderer.set_still_lighting(still_lighting)
	if lighting_refused != "":
		push_warning("WorldView: " + lighting_refused)
	match what[0]:
		"live":
			# APP-LOCKED-ORTHO: the live world is drawn through the render core only.
			if renderer.has_method("set_core_only"):
				renderer.set_core_only(true)
				set_free_camera(true)
			# CAM-POSE: a pose asked before the renderer started, for the world it attaches to.
			if _opening != null and renderer.has_method("free_open_at"):
				renderer.free_open_at(_opening)
			_opening = null
			renderer.attach(what[1])
			_open_frame_log()
		"candidate":
			if input_enabled:
				renderer.show_candidate(what[1], what[2])
			else:
				renderer.show_thumbnail(what[1], what[2])


## VRAM-FIT: the renderer's video-memory lines (the first fault of an episode with what
## failed, each step down or back up, full quality again) into the app's log: a few an
## episode, never one a frame.
func _log_video_memory() -> void:
	if not renderer.has_method("take_video_memory_notes"):
		return
	for line in renderer.take_video_memory_notes():
		print(line)


## VRAM-FIT: what the player is told of the picture's fit to video memory: 0 full quality,
## 1 lower quality, 2 lower resolution, 3 nothing drawn (video memory full, retrying).
func video_memory_state() -> int:
	if renderer == null or _static or not renderer.has_method("video_memory_state"):
		return 0
	return int(renderer.video_memory_state())


## RF-VRAM: whether the app was started with `--print-world-fps` (Godot's own arguments, as
## `scripts/run-game.sh --print-world-fps` passes it, or after `--`).
static func print_world_fps_asked() -> bool:
	var flag := "--print-world-fps"
	return flag in OS.get_cmdline_user_args() or flag in OS.get_cmdline_args()


## RF-VRAM: one `--print-world-fps` line from two samples `seconds` apart. The renderer can
## finish several camera pictures (`free_frames`) between Godot updates. This view accepts
## at most one new picture per update (`frames_shown`, all camera modes). Godot's own fps
## counts every loop. World versions count the renderer's `adoptions`. VRAM samples include
## the peak. This diagnostic goes to stdout only. While the
## card is short (FREE-CAM-OOM) the line also names the fit's step: full settings, halved
## plant job room (same picture), plants without supersampling, smaller pictures stretched
## over the view, then nothing drawn. COVER-FAULTS: only while it is: a free frame faulted
## within the line's span, or the fit stands below full settings. A fault the fit recovered
## from at full settings is no shortage now (Wrysk 2026-12-05 saw "OUT OF VRAM: fit step 0
## after 1 faults" on every line of a session after one fault, its picture whole).
static func world_fps_line(s0: Dictionary, s1: Dictionary, seconds: float, godot_fps: float) -> String:
	var d := func(k: String) -> float: return float(s1.get(k, 0.0)) - float(s0.get(k, 0.0))
	var dt := maxf(seconds, 0.001)
	var line := ("world fps: %.1f camera pictures/s rendered, %.1f pictures/s accepted by Godot, "
		+ "%.2f world versions/s, VRAM %.0f MiB (peak %.0f), Godot loop %.0f fps") % [
		d.call("free_frames") / dt, d.call("frames_shown") / dt, d.call("adoptions") / dt,
		float(s1.get("vram_mib", 0.0)), float(s1.get("vram_peak_mib", 0.0)), godot_fps]
	var step := int(s1.get("free_fit_step", 0))
	if step > 0 or int(d.call("free_faults")) > 0:
		line += ", OUT OF VRAM: fit step %d after %d faults" % [step, int(s1.get("free_faults", 0))]
	return line


func _print_world_fps() -> void:
	var now := Time.get_ticks_msec()
	var first := _world_fps_prev.is_empty()
	if not first and now - _world_fps_at < 1000:
		return
	var s: Dictionary = renderer.stats()
	if s.is_empty():
		_world_fps_prev = s
		return
	s["frames_shown"] = frames_shown
	# A new renderer starts its counts again: this second has no line.
	if not first and float(s.get("free_frames", 0.0)) >= float(_world_fps_prev.get("free_frames", 0.0)):
		print(world_fps_line(_world_fps_prev, s, (now - _world_fps_at) / 1000.0, Engine.get_frames_per_second()))
	_world_fps_prev = s
	_world_fps_at = now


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
	var status: Dictionary = session.status() if session != null else {}
	var d := func(k: String) -> float: return float(s1.get(k, 0.0)) - float(s0.get(k, 0.0))
	var nf: float = d.call("pass_fixed_n")
	var nfree: float = d.call("pass_free_n")
	# RF-SWITCH 4b: the GPU world's stages are timed per feed frame of their own.
	var nfeed: float = d.call("feed_pass_n")
	var passes := {}
	for k in s1.keys():
		var key := str(k)
		if key.begins_with("pass_") and key.ends_with("_ms"):
			var n := nf if key.begins_with("pass_fixed_") else (nfeed if key.begins_with("pass_feed_") else nfree)
			if n > 0.0:
				passes[key.trim_prefix("pass_").trim_suffix("_ms")] = d.call(key) / n
	# RB-PACK: the pack phases' ms (and `#` counts) summed over this frame's packs.
	var laps := {}
	for k in s1.keys():
		var key := str(k)
		if key.begins_with("lap_"):
			var v: float = d.call(key)
			if v != 0.0:
				laps[key.trim_prefix("lap_")] = v
	var vp := get_viewport().get_viewport_rid()
	var line := {
		"t_ms": Time.get_ticks_msec(),
		"frame_ms": delta * 1000.0,
		"fps": Performance.get_monitor(Performance.TIME_FPS),
		"process_ms": Performance.get_monitor(Performance.TIME_PROCESS) * 1000.0,
		"view_process_ms": _process_ms,
		"took": _last_took,
		"frame_path": _last_frame_path,
		"handoff_mode": frame_path,
		"handoff_state": handoff_state,
		"handoff_frames": d.call("handoff_frames"),
		"handoff_service_ms": _last_handoff_service_ms,
		"handoff_upload_ms": _last_handoff_upload_ms,
		"cpu_upload_ms": _last_cpu_upload_ms,
		"take_ms": _last_take_ms,
		"upload_ms": _last_upload_ms,
		"bridge_ms": _last_handoff_service_ms + _last_take_ms + _last_upload_ms,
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
		"pack_laps": laps,
	}
	for key in ["packs", "pack_ms", "snapshots", "snapshot_ms", "free_uploads", "free_uploads_owed", "free_frames", "present_wait_ms", "present_calls", "pack_hold_ms", "whole_paths", "remeshed_chunks", "mesh_all_reclasses", "full_uploads", "adoptions", "installed_chunks"]:
		line[key] = d.call(key)
	for key in ["present_wait_max_ms", "pack_hold_max_ms", "pack_max_ms"]:
		line[key] = s1.get(key, 0.0)
	line["tick"] = status.get("tick", 0)
	line["session_stepped"] = status.get("stepped", 0)
	line["feed_updates"] = status.get("feed_updates", 0)
	line["step_ms"] = status.get("step_ms", 0.0)
	line["feed_ms"] = status.get("feed_ms", 0.0)
	line["pass_free_n"] = nfree
	line["feed_pass_n"] = nfeed
	line["pass_fixed_n"] = nf
	# RF-SWITCH 4b (the render feed's bench keys): interval deltas of the list and scrub
	# counters; the post and producer as cumulative means with counts; the latest plant cell
	# count, RSS and VRAM. Absent from a renderer that has none.
	for key in ["list_records", "list_bytes", "scrub_fixed_texels"]:
		if s1.has(key):
			line[key] = d.call(key)
	for key in ["post_ms", "post_updates", "producer_ms", "producer_updates", "plant_cell_count", "rss_mib", "vram_mib"]:
		if s1.has(key):
			line[key] = s1[key]
	_frame_log.store_line(JSON.stringify(line))


func _take_frame() -> void:
	_last_frame_path = ""
	_last_handoff_upload_ms = 0.0
	_last_cpu_upload_ms = 0.0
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
	var handoff_before := handoff_frames
	var handed := _handoff_upload(f, w, h)
	if handoff_frames > handoff_before:
		_last_frame_path = "gpu"
	_last_handoff_upload_ms = (Time.get_ticks_usec() - at) / 1000.0
	if not handed:
		var uploading := Time.get_ticks_usec()
		var hdr := bool(f.get("hdr", false))
		var img_fmt := Image.FORMAT_RGBAH if hdr else Image.FORMAT_RGBA8
		# The CPU way: one Image reused through set_data (BRIDGE-REUSE), a fresh one after a
		# GPU frame (that left _image null), a format change, when reuse is off, or once a save has the last one.
		if _image == null or not reuse_image or _image_lent or _image.get_format() != img_fmt:
			_image = Image.create_from_data(w, h, false, img_fmt, f["rgba"])
			_image_lent = false
		else:
			_image.set_data(w, h, false, img_fmt, f["rgba"])
		if not (_texture is ImageTexture) or Vector2i(w, h) != raster_size or _image_hdr != hdr:
			_texture = ImageTexture.create_from_image(_image)
		else:
			(_texture as ImageTexture).update(_image)
		_image_hdr = hdr
		last_frame_path = "cpu"
		_last_frame_path = "cpu"
		_last_cpu_upload_ms = (Time.get_ticks_usec() - uploading) / 1000.0
	_last_upload_ms = (Time.get_ticks_usec() - at) / 1000.0
	upload_ms += _last_upload_ms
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
	# Today's camera, for the fixed view (and where a free camera framed afresh starts). Not
	# sent while the free camera draws: its frames keep no fixed-view centre, and a new world
	# framed from a stale one would open off to one side (APP-LOCKED-ORTHO).
	if renderer != null and baseline_size.x > 0 and not free_camera:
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


## `_screen_to_frame` one axis at a time: `[source, x_ok, y_ok]`, the source point as it
## computes it and whether each coordinate is on the frame. Every test it makes on x depends on
## `p.x` alone and every test on y on `p.y` alone, so `_screen_to_frame(p)` is `source` when
## both hold and (-1, -1) otherwise (captures rely on this: `_capture_plan`).
func _frame_axes(p: Vector2) -> Array:
	if frame_free:
		if size.x <= 0.0 or size.y <= 0.0 or raster_size.x <= 0:
			return [Vector2(-1, -1), false, false]
		var q := Vector2(floorf(p.x * raster_size.x / size.x), floorf(p.y * raster_size.y / size.y))
		return [q, p.x >= 0.0 and p.x < size.x, p.y >= 0.0 and p.y < size.y]
	if baseline_size.x <= 0:
		return [Vector2(-1, -1), false, false]
	var delta := (p - size * 0.5) * _step()
	var world := _center + delta
	var source := _source_center() + (p - size * 0.5) * _step() * frame_factor
	if _wrap_frame():
		source.x = fposmod(source.x, float(maxi(baseline_size.x, 1)) * frame_factor)
	var x_ok := p.x >= 0.0 and p.x < size.x and absf(delta.x) < baseline_size.x * 0.5 \
		and source.x >= 0.0 and source.x < raster_size.x
	var y_ok := p.y >= 0.0 and p.y < size.y and world.y >= 0.0 and world.y < baseline_size.y \
		and source.y >= 0.0 and source.y < raster_size.y
	return [source, x_ok, y_ok]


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
		_end_orbit()
		_wheel_end()
		return
	if event is InputEventMouseMotion:
		_mouse = event.position
	if not drone and tool != null and tool.tool_input(event):
		_world_clicks.drop()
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
		if drone:
			# DRONE: the wheel sets the flying speed.
			drone_speed = clampf(drone_speed * pow(DRONE_SPEED_STEP, direction * maxf(event.factor, 1.0)),
					DRONE_SPEED_MIN, DRONE_SPEED_MAX)
		elif event.alt_pressed:
			renderer.free_step_slice(int(direction))
		else:
			var factor := pow(ZOOM_WHEEL_STEP, -direction * maxf(event.factor, 1.0))
			# ZOOM-LATCH: a notch of the running gesture keeps its anchor; any other picks one.
			var held: bool = _wheel_at.x >= 0.0 and _wheel_quiet_s < ZOOM_ANCHOR_QUIET_S \
					and event.position.distance_to(_wheel_at) <= ZOOM_ANCHOR_MOVE_PX
			if held and renderer.has_method("free_wheel_zoom_held"):
				renderer.free_wheel_zoom_held(factor)
			elif renderer.has_method("free_wheel_zoom"):
				renderer.free_wheel_zoom(factor)
				_wheel_at = event.position
			else:
				renderer.free_zoom(factor)
				_wheel_at = event.position
			_wheel_quiet_s = 0.0
		accept_event()
	elif event is InputEventMouseButton and event.button_index in [MOUSE_BUTTON_RIGHT, MOUSE_BUTTON_MIDDLE]:
		if event.pressed:
			_wheel_end()
		# Locked, the view keeps its side and tilt: no orbit.
		if event.pressed and not locked_view():
			_orbiting = true
			# ORBIT-PIVOT: the drag turns about the surface under the press. DRONE: about the
			# eye, with the pointer hidden and held so the look can turn as far as it likes.
			_orbit_at = Vector2(-1, -1) if drone else _screen_to_picture(event.position)
			if drone:
				_drone_look_at = event.position
				Input.mouse_mode = Input.MOUSE_MODE_CAPTURED
			if renderer.has_method("free_orbit_begin"):
				renderer.free_orbit_begin(_orbit_at)
		else:
			_end_orbit()
		accept_event()
	elif event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT:
		if event.pressed:
			_wheel_end()
			_dragging = true
			_drag_moved = false
			_press_at = event.position
			# CAM: a drag holds the surface under the press under the cursor. DRONE-FEEL: not
			# flying: a left drag never pans the drone (a click still picks).
			_drag_pans = not drone
			if _drag_pans and renderer.has_method("free_pan_begin"):
				renderer.free_pan_begin(_picture_delta(event.position))
		else:
			if _dragging and not _drag_moved:
				_world_clicks.add(false, event.position)
			if _dragging and _drag_pans and renderer.has_method("free_pan_end"):
				renderer.free_pan_end()
			_dragging = false
			_drag_pans = false
		accept_event()
	elif event is InputEventMouseMotion:
		_mouse = event.position
		if _orbiting:
			# Wrysk, 2026-12-02: "left/right orbiting is inverted and confusing". Dragging right now
			# carries the near side of what the camera turns about to the right, with the cursor.
			var dyaw: float = event.relative.x * FREE_TURN_PER_PX
			var dpitch: float = event.relative.y * FREE_TILT_PER_PX
			if renderer.has_method("free_orbit_drag"):
				renderer.free_orbit_drag(dyaw, dpitch)
			else:
				renderer.free_orbit(dyaw, dpitch)
		elif _dragging:
			var first: bool = not _drag_moved and event.position.distance_to(_press_at) > CLICK_SLOP_PX
			if first:
				_drag_moved = true
				if _drag_pans:
					stop_follow()
			if not _drag_moved or not _drag_pans:
				pass
			elif renderer.has_method("free_pan_to"):
				# CAM: the point pressed on goes under the cursor (the cursor's picture point, so
				# the drag is the cursor's whole way from the press, the slop included).
				renderer.free_pan_to(_picture_delta(event.position))
			else:
				renderer.free_pan_pixels(_picture_delta(event.position - _press_at if first else event.relative))


## ORBIT-PIVOT: an orbit drag ends (let go, or cut off): the renderer lets its pivot go.
## ZOOM-LATCH: the wheel gesture ends; the next notch picks a new anchor.
func _wheel_end() -> void:
	_wheel_at = Vector2(-1, -1)
	_wheel_quiet_s = 0.0


## ZOOM-LATCH, for the tests: whether a wheel gesture is running (its anchor held).
func wheel_gesture_held() -> bool:
	return _wheel_at.x >= 0.0


func _end_orbit() -> void:
	if _drone_look_at.x >= 0.0:
		Input.mouse_mode = Input.MOUSE_MODE_VISIBLE
		get_viewport().warp_mouse(get_global_transform_with_canvas() * _drone_look_at)
		_drone_look_at = Vector2(-1, -1)
	var was := _orbiting
	_orbiting = false
	_orbit_at = Vector2(-1, -1)
	if was and free_camera and renderer != null and renderer.has_method("free_orbit_end"):
		renderer.free_orbit_end()


## Screen pixels as picture pixels (the free camera's picture covers the view); a screen
## point as a picture point too (it is linear).
func _picture_delta(d: Vector2) -> Vector2:
	if size.x <= 0.0 or size.y <= 0.0 or raster_size.x <= 0:
		return d
	return Vector2(d.x * raster_size.x / size.x, d.y * raster_size.y / size.y)


func _notification(what: int) -> void:
	if what == NOTIFICATION_PREDELETE and _rd != null:
		# FRAME-HANDOFF: the GPU textures go with the view (RenderingDevice frees each once
		# the frames using it are done); the shared images go with the renderer, once a later
		# frame confirms Godot is done with them (its deferred owner).
		if _rd_texture != null:
			_rd_texture.texture_rd_rid = RID()
		for gen in _slot_rids:
			for rid in _slot_rids[gen]:
				_rd.free_rid(rid)
		_slot_rids.clear()
		_slot_hdr.clear()
		for rid in [_display, _check, _tick, _scratch, _scratch_hdr]:
			if rid.is_valid():
				_rd.free_rid(rid)
	elif what == NOTIFICATION_MOUSE_EXIT:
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
	# DRONE-THIRD: the face blinks whether or not the keys are read.
	if drone_third and drone_face != null and drone_face.step(delta):
		renderer.set_drone_face(drone_face.image)
	if not _input_allowed():
		return
	if drone and renderer.has_method("free_drone") and not renderer.free_drone():
		# A camera framed afresh (a new world) orbits again.
		drone = false
		drone_third = false
		drone_velocity = Vector3.ZERO
		_end_orbit()
	if drone:
		_drone_fly(delta)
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
	# CAM-TRIAGE (Wrysk 2026-12-10, card 20261210-whw8d): the pointer resting at the screen's edge
	# pans nothing. The camera moves only when the player moves it.
	if dir != Vector2.ZERO:
		stop_follow()
		# Today's pan speed: PAN_SPEED view widths a second, here in picture heights.
		var k := PAN_SPEED * size.x / maxf(size.y, 1.0) * delta
		var d := dir.limit_length(1.0) * k
		renderer.free_pan_views(d.x, -d.y)
	# Held Q/E turn the free camera; locked, a press snaps a side (_unhandled_key_input).
	var turn := 0.0
	if not locked_view():
		if Input.is_key_pressed(KEY_Q):
			turn -= 1.0
		if Input.is_key_pressed(KEY_E):
			turn += 1.0
	if turn != 0.0:
		renderer.free_orbit(turn * FREE_TURN_PER_S * delta, 0.0)


## DRONE: the keys fly the eye: WASD (or the arrows, or the left stick) along the look and
## sideways, Space and Ctrl straight up and down, Shift faster; Q/E turn in place.
func _drone_fly(delta: float) -> void:
	var dir := Vector3.ZERO
	if Input.is_key_pressed(KEY_LEFT) or Input.is_key_pressed(KEY_A):
		dir.x -= 1.0
	if Input.is_key_pressed(KEY_RIGHT) or Input.is_key_pressed(KEY_D):
		dir.x += 1.0
	if Input.is_key_pressed(KEY_UP) or Input.is_key_pressed(KEY_W):
		dir.z += 1.0
	if Input.is_key_pressed(KEY_DOWN) or Input.is_key_pressed(KEY_S):
		dir.z -= 1.0
	if Input.is_key_pressed(KEY_SPACE):
		dir.y += 1.0
	if Input.is_key_pressed(KEY_CTRL):
		dir.y -= 1.0
	var stick := Vector2(Input.get_joy_axis(0, JOY_AXIS_LEFT_X), Input.get_joy_axis(0, JOY_AXIS_LEFT_Y))
	if stick.length() > STICK_DEADZONE:
		dir += Vector3(stick.x, 0.0, -stick.y)
	dir = dir.limit_length(1.0)
	# DRONE-FEEL: the speed from the base, the height above the ground, the hold and Shift.
	_drone_held_s = _drone_held_s + delta if dir != Vector3.ZERO else 0.0
	var target := Vector3.ZERO
	if dir != Vector3.ZERO:
		target = dir * drone_target_speed(Input.is_key_pressed(KEY_SHIFT))
	var tau := DRONE_EASE_UP_S if dir != Vector3.ZERO else DRONE_EASE_STOP_S
	drone_velocity += (target - drone_velocity) * (1.0 - exp(-delta / tau))
	if dir == Vector3.ZERO and drone_velocity.length() < 0.05:
		drone_velocity = Vector3.ZERO
	if drone_velocity != Vector3.ZERO:
		var d := drone_velocity * delta
		# The renderer says how far the eye went. Stopped by the ground or the clouds, the drone
		# is no faster than that: its speed reads true, and it does not have to fly a stored
		# speed off before it can leave.
		var flown = renderer.free_fly(d.x, d.y, d.z)
		if flown is float and delta > 0.0 and flown < d.length() * 0.999:
			drone_velocity = drone_velocity.limit_length(flown / delta)
	var turn := 0.0
	if Input.is_key_pressed(KEY_Q):
		turn -= 1.0
	if Input.is_key_pressed(KEY_E):
		turn += 1.0
	if turn != 0.0:
		renderer.free_orbit(turn * FREE_TURN_PER_S * delta, 0.0)


## DRONE-FEEL: the speed the held keys fly at now, voxels a second: the wheel's base, times the
## height factor (the eye's height above the ground under it), times the hold ramp, times
## DRONE_BOOST when `boost`, capped at DRONE_SPEED_CAP.
func drone_target_speed(boost: bool) -> float:
	var height := 0.0
	if renderer != null and renderer.has_method("free_drone_height"):
		height = float(renderer.free_drone_height())
	var high := clampf(height / DRONE_HEIGHT_UNIT, 1.0, DRONE_HEIGHT_MAX)
	var ramp := 1.0 + (DRONE_RAMP_MAX - 1.0) * clampf(_drone_held_s / DRONE_RAMP_S, 0.0, 1.0)
	return minf(drone_speed * high * ramp * (DRONE_BOOST if boost else 1.0), DRONE_SPEED_CAP)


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
	if not drone and tool != null and tool.tool_key(event):
		get_viewport().set_input_as_handled()
		return
	if event.physical_keycode == KEY_HOME:
		reset_framing()
		get_viewport().set_input_as_handled()
	elif event.physical_keycode == DRONE_KEY and free_camera and renderer != null:
		set_drone(not drone)
		get_viewport().set_input_as_handled()
	elif event.physical_keycode == THIRD_KEY and drone and renderer != null:
		set_drone_third(not drone_third)
		get_viewport().set_input_as_handled()
	elif event.physical_keycode in [SIDE_PREV_KEY, SIDE_NEXT_KEY] and locked_view():
		renderer.free_turn_side(-1 if event.physical_keycode == SIDE_PREV_KEY else 1)
		get_viewport().set_input_as_handled()
	elif event.physical_keycode == TOP_KEY and locked_view():
		renderer.free_set_top(not bool(renderer.free_camera().get("top", false)))
		get_viewport().set_input_as_handled()
	elif event.physical_keycode == STREAM_KEY and free_camera and renderer != null:
		free_stream = "flat" if free_stream == "sheet" else "sheet"
		renderer.free_set_stream(free_stream)
		get_viewport().set_input_as_handled()


## DEV-PANEL: the free camera's falling water look, as STREAM_KEY toggles it ("sheet",
## "flat", "noedges" or "smooth"; `WorldRenderer.free_set_stream`). Kept for this run only;
## a renderer started later gets it from `_apply_free`. "" or why not.
func set_free_stream(look: String) -> String:
	if not look in ["sheet", "flat", "noedges", "smooth"]:
		return "no stream look \"%s\"" % look
	free_stream = look
	if free_camera and renderer != null:
		renderer.free_set_stream(free_stream)
	return ""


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

## Both receivers act on the same GPU reply at the release pixel.
func _on_world_pick(_pressed: bool, result: Dictionary, _data) -> void:
	animal_clicked.emit(int(result.get("animal", -1)))
	cell_clicked.emit(result.get("cell", Vector3i(-1, -1, -1)))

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


## A view point as the free camera's picture pixel, the pixel a pick there reports as `at`;
## (−1, −1) off the picture.
func picture_at(p: Vector2) -> Vector2:
	return _screen_to_picture(p)


## PLAN-VIEW: keep the free camera's pick at picture pixel `at` whatever the pointer does, so
## a click can wait for the pick of the pixel it was made at; (−1, −1) lets it follow the
## pointer again.
func hold_pick(at: Vector2) -> void:
	if at == _pick_hold:
		return
	_pick_hold = at
	if at.x >= 0.0 and free_camera and renderer != null:
		renderer.free_set_pointer(at, PICK_MIN_PX * 0.5)


## What the newest free frame was drawn from (its camera, and the view's and picture's sizes):
## equal while nothing on screen has moved; null when not known.
func shown_camera_key() -> Variant:
	if renderer == null or not frame_free or not renderer.has_method("free_camera"):
		return null
	var c: Dictionary = renderer.free_camera()
	if not c.has("drawn_focus"):
		return null
	return [c.get("drawn_zoom"), c.get("drawn_yaw"), c.get("drawn_pitch"), c.get("drawn_focus"), c.get("perspective"), size, raster_size]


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
