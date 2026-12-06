extends Control
## The Settings page: animal motion, zoom scope and rendering choices. **Movement**: Smooth (they glide between
## ticks) or Stepped (they hop a voxel at a time and turn in steps, as the old stamped
## animals did). **Subpixel** placement, for Smooth only: on, they glide between pixels;
## off, they move a whole pixel at a time. A change applies to the running world at once
## (`changed`); the shell keeps it for this viewer. Turn counts and blends stay in the
## presets and the config.
##
## The look is settings.tscn, laid out in the editor from ui/neon/ (round 4's Settings
## view): Movement is a two-stop NeonDotSlider, Subpixel a NeonCheckbox, greyed under
## Stepped; Particle effects a four-stop NeonDotSlider (Off / Low / Medium / High), the
## same control as Movement, stored by the shell under [view] (`particles_changed`); the
## renderer eases a change in and out. Zoom scope is a NeonCheckbox, stored under [view]
## (`scope_changed`). Fine models a NeonCheckbox and Fine detail a two-stop
## NeonDotSlider (Normal / Fine: a fine voxel's pixels at 1080 rows), and Animal style a two-stop
## NeonDotSlider (Skin / Live: how rigged fine animals draw), all stored under [view]. Fixed
## Camera is a NeonCheckbox, off by default (CAM, Wrysk 2026-12-01: "orbit / free camera
## should always be the world default. make the toggle in settings and not a keybind"): on,
## the live world is drawn from the locked orthographic view; stored under [view]
## `fixed_camera` (`fixed_camera_changed`) and applied to a running world at once. The
## fields scroll under the fixed heading when they are taller than the panel (UI-LOAD, Wrysk
## 2026-10-25: "the settings panel is overflowing.. it needs to scroll.."): FormScroll is the
## kit's fading scroll (NeonFadeMask, as the field guide's lists) with its bar shown, the
## wheel and the bar scroll it, and focus moving to a field scrolls it into view. This
## script only wires them. It is the tabbed page's Settings tab
## (ui/tabbed_page/), which holds the frame, tabs and hints around it. Without a shell
## (the editor, or a picture of the scene) it keeps the scene's sample values; under the
## shell it starts hidden and the tabbed page shows it.

signal changed(movement: String, subpixel: bool)
signal scope_changed(enabled: bool)
signal particles_changed(level: String)
signal fine_changed(enabled: bool)
signal fine_detail_changed(detail: String)
signal render_scale_changed(percent: int)
signal antialiasing_changed(choice: String)
signal vine_fine_changed(enabled: bool)
signal sun_shadows_changed(choice: String)
signal fine_draw_changed(draw: String)
signal fixed_camera_changed(on: bool)

## The slider's stops, left to right.
const RENDER_SCALES := [100, 67, 50]
const ANTIALIASING := ["smooth", "four_samples"]
const SUN_SHADOWS := ["map", "traced"]
const MOVEMENTS := ["smooth", "stepped"]
## The particle slider's stops, left to right (`WorldRenderer.set_particle_level`'s names).
const PARTICLE_LEVELS := ["off", "low", "medium", "high"]
## The fine detail slider's stops (`WorldRenderer.set_fine_detail`'s names).
const FINE_DETAILS := ["normal", "fine"]
## The animal style slider's stops (`WorldRenderer.set_fine_animal_draw`'s names).
const FINE_DRAWS := ["skin", "live"]

## The shell (main.gd); null in the editor or a picture, which keeps the sample values.
var shell: Node
var movement := "smooth"
var subpixel := true
var scope_enabled := true
var particle_level := "off"
var fine_detail := "normal"
var fine_draw := "skin"
var fixed_camera := false

@onready var _scope: NeonCheckbox = %ZoomScope
@onready var _movement: NeonDotSlider = %Movement
@onready var _subpixel: NeonCheckbox = %Subpixel
@onready var _fine: NeonCheckbox = %FineModels
@onready var _particles: NeonDotSlider = %Particles
@onready var _fine_detail: NeonDotSlider = %FineDetail
@onready var _render_scale: NeonDotSlider = %RenderScale
@onready var _antialiasing: NeonDotSlider = %Antialiasing
@onready var _vine_fine: NeonDotSlider = %VineFine
@onready var _sun_shadows: NeonDotSlider = %SunShadows
@onready var _fine_draw: NeonDotSlider = %FineDraw
@onready var _fixed_camera: NeonCheckbox = %FixedCamera
## The fields' scroll (tests and pictures read and set it).
@onready var scroll: ScrollContainer = %FormScroll


func _ready() -> void:
	_movement.changed.connect(_on_movement)
	_subpixel.toggled.connect(_on_subpixel)
	_scope.toggled.connect(func(on: bool):
		scope_enabled = on
		scope_changed.emit(on))
	_particles.changed.connect(_on_particles)
	_fine.toggled.connect(func(on: bool): fine_changed.emit(on))
	_fine_detail.changed.connect(_on_fine_detail)
	_render_scale.changed.connect(func(i: int): render_scale_changed.emit(RENDER_SCALES[i]))
	_antialiasing.changed.connect(func(i: int):
		_sync_scale()
		antialiasing_changed.emit(ANTIALIASING[i]))
	_vine_fine.changed.connect(func(i: int): vine_fine_changed.emit(i == 1))
	_sun_shadows.changed.connect(func(i: int): sun_shadows_changed.emit(SUN_SHADOWS[i]))
	_fine_draw.changed.connect(_on_fine_draw)
	_fixed_camera.toggled.connect(func(on: bool):
		fixed_camera = on
		fixed_camera_changed.emit(on))
	if shell == null:
		# By itself: the sample page stays as laid out.
		movement = MOVEMENTS[_movement.index]
		subpixel = _subpixel.button_pressed
		particle_level = PARTICLE_LEVELS[_particles.index]
		fine_detail = FINE_DETAILS[_fine_detail.index]
		fine_draw = FINE_DRAWS[_fine_draw.index]
		fixed_camera = _fixed_camera.button_pressed
		_sync()
		return
	visible = false
	scope_enabled = shell.settings.get_value("view", "zoom_scope", true)
	particle_level = _particle_level_of(shell)
	_fine.set_pressed_no_signal(shell.current_fine_enabled())
	fine_detail = _fine_detail_of(shell)
	fine_draw = _fine_draw_of(shell)
	fixed_camera = _fixed_camera_of(shell)
	_sync()


## Fixed Camera: the viewer's stored choice (off when never made).
static func _fixed_camera_of(p_shell: Node) -> bool:
	return bool(p_shell.current_fixed_camera()) if p_shell.has_method("current_fixed_camera") else false


func _on_fine_draw(i: int) -> void:
	var value: String = FINE_DRAWS[i]
	if fine_draw == value:
		return
	fine_draw = value
	fine_draw_changed.emit(value)


## The animal style in force, as the shell says (the stored one, else the renderer's config).
static func _fine_draw_of(p_shell: Node) -> String:
	var draw: String = p_shell.current_fine_animal_draw() if p_shell.has_method("current_fine_animal_draw") else "skin"
	return draw if FINE_DRAWS.has(draw) else "skin"


func _on_fine_detail(i: int) -> void:
	var value: String = FINE_DETAILS[i]
	if fine_detail == value:
		return
	fine_detail = value
	fine_detail_changed.emit(value)


## The fine detail in force, as the shell says (the stored one, else the renderer's config).
static func _fine_detail_of(p_shell: Node) -> String:
	var detail: String = p_shell.current_fine_detail() if p_shell.has_method("current_fine_detail") else "normal"
	return detail if FINE_DETAILS.has(detail) else "normal"


func _on_particles(i: int) -> void:
	var value: String = PARTICLE_LEVELS[i]
	if particle_level == value:
		return
	particle_level = value
	particles_changed.emit(value)


## The level in force, as the shell says (the stored one, else the renderer's config).
static func _particle_level_of(p_shell: Node) -> String:
	var level: String = p_shell.current_particle_level() if p_shell.has_method("current_particle_level") else "off"
	return level if PARTICLE_LEVELS.has(level) else "off"


func _on_movement(i: int) -> void:
	var value: String = MOVEMENTS[i]
	if movement == value:
		return
	movement = value
	_sync()
	changed.emit(movement, subpixel)


func _on_subpixel(on: bool) -> void:
	subpixel = on
	_sync()
	changed.emit(movement, subpixel)


## Show it with the settings in force.
func open(p_movement: String, p_subpixel: bool) -> void:
	_read_shell()
	set_values(p_movement, p_subpixel)
	visible = true
	# It opens at the top, whatever was scrolled when it last closed.
	scroll.scroll_vertical = 0
	focus_first()


## DEV-PANEL: show the settings in force as they are now, without moving the focus or the
## scroll (the dev panel changes them while this page may be open).
func sync_from_shell() -> void:
	if shell == null:
		return
	_read_shell()
	var m: Dictionary = shell.current_motion()
	set_values(m["movement"], m["subpixel"])


## The shell's stored choices, where the page keeps its own copy of them.
func _read_shell() -> void:
	if shell == null:
		return
	if shell.has_method("current_scope_enabled"):
		scope_enabled = shell.current_scope_enabled()
	particle_level = _particle_level_of(shell)
	_fine.set_pressed_no_signal(shell.current_fine_enabled())
	_fine.queue_redraw()
	fine_detail = _fine_detail_of(shell)
	fine_draw = _fine_draw_of(shell)
	fixed_camera = _fixed_camera_of(shell)


## Show these settings without reporting a change.
func set_values(p_movement: String, p_subpixel: bool) -> void:
	movement = "stepped" if p_movement == "stepped" else "smooth"
	subpixel = p_subpixel
	_sync()


func focus_first() -> void:
	_movement.grab_focus()


## Movement: Smooth or Stepped, as a viewer would move the slider.
func choose_movement(value: String) -> void:
	_movement.choose(MOVEMENTS.find("stepped" if value == "stepped" else "smooth"))


## Subpixel on or off, as a viewer would tick it (nothing under Stepped, where it is off).
func choose_subpixel(on: bool) -> void:
	if not _subpixel.disabled:
		_subpixel.button_pressed = on


## Fine detail: "normal" or "fine", as a viewer would move the slider.
func choose_fine_detail(detail: String) -> void:
	var i := FINE_DETAILS.find(detail)
	if i >= 0:
		_fine_detail.choose(i)


## Animal style: "skin" or "live", as a viewer would move the slider.
func choose_fine_draw(draw: String) -> void:
	var i := FINE_DRAWS.find(draw)
	if i >= 0:
		_fine_draw.choose(i)


## Particle effects: "off", "low", "medium" or "high", as a viewer would move the slider.
func choose_particles(level: String) -> void:
	var i := PARTICLE_LEVELS.find(level)
	if i >= 0:
		_particles.choose(i)


## Fixed Camera on or off, as a viewer would tick it.
func choose_fixed_camera(on: bool) -> void:
	_fixed_camera.button_pressed = on


func subpixel_enabled() -> bool:
	return not _subpixel.disabled


func _sync_scale() -> void:
	var disabled := _antialiasing.index == 1
	_render_scale.disabled = disabled
	var row := _render_scale.get_parent()
	row.get_node("Label").modulate.a = _render_scale.modulate.a
	row.get_parent().get_node("Note").modulate.a = _render_scale.modulate.a
	var after: Control = _vine_fine if disabled else _render_scale
	_antialiasing.focus_neighbor_bottom = _antialiasing.get_path_to(after)
	var before: Control = _antialiasing if disabled else _render_scale
	_vine_fine.focus_neighbor_top = _vine_fine.get_path_to(before)


func _sync() -> void:
	if shell != null and shell.has_method("current_antialiasing"):
		_antialiasing.index = ANTIALIASING.find(shell.current_antialiasing())
		var percent: int = shell.current_render_scale()
		var nearest := 0
		for i in RENDER_SCALES.size():
			if absi(RENDER_SCALES[i] - percent) < absi(RENDER_SCALES[nearest] - percent):
				nearest = i
		_render_scale.index = nearest
	_sync_scale()
	if shell != null and shell.has_method("current_vine_fine"):
		_vine_fine.index = int(shell.current_vine_fine())
	if shell != null and shell.has_method("current_sun_shadows"):
		_sun_shadows.index = maxi(0, SUN_SHADOWS.find(shell.current_sun_shadows()))
	_scope.set_pressed_no_signal(scope_enabled)
	_scope.queue_redraw()
	_movement.index = MOVEMENTS.find(movement)
	_particles.index = maxi(PARTICLE_LEVELS.find(particle_level), 0)
	_fine_detail.index = maxi(FINE_DETAILS.find(fine_detail), 0)
	_fine_draw.index = maxi(FINE_DRAWS.find(fine_draw), 0)
	_fixed_camera.set_pressed_no_signal(fixed_camera)
	_fixed_camera.queue_redraw()
	_subpixel.set_pressed_no_signal(subpixel)
	_subpixel.disabled = movement == "stepped"
	_subpixel.queue_redraw()
