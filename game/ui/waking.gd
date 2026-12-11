extends Control
## The timeline owns the feed and the gimbal. The renderer owns the drone's eye.
signal finished

@export_range(0, 1) var tear := 0.0
@export_range(0, 1) var mono := 0.0
@export_range(0, 1) var blur := 0.0
@export var look_yaw_deg := 0.0
@export var look_pitch_deg := 0.0
@export_enum("Off", "No sync", "Sync", "Focus") var feed_status := 0
@export_range(0, 3) var readouts := 0

@onready var player: AnimationPlayer = $AnimationPlayer
@onready var effect: ColorRect = $Effect
@onready var status: PanelContainer = $StatusAnchor/Status
@onready var reading: Label = $StatusAnchor/Status/Row/Reading
@onready var steps: Control = $StatusAnchor/Status/Row/Steps
@onready var focus_marks: Control = $Focus
var _view
var _screen
var _applied := Vector2.ZERO

func _ready() -> void:
	player.mixer_applied.connect(_apply)
	player.animation_finished.connect(func(_clip): finish())
	steps.draw.connect(_draw_steps)
	focus_marks.draw.connect(_draw_focus)

func start(view, screen) -> void:
	_view = view
	_screen = screen
	_screen.pick(-1)
	status.modulate = screen.ink
	focus_marks.modulate = screen.ink
	effect.material.set_shader_parameter("ink", screen.ink)
	player.play(&"waking")
	player.advance(0)

func _apply() -> void:
	if not visible or _screen == null:
		return
	effect.visible = tear > 0 or mono > 0 or blur > 0
	if effect.visible:
		effect.material.set_shader_parameter("tear", tear)
		effect.material.set_shader_parameter("mono", mono)
		effect.material.set_shader_parameter("blur", blur)
		effect.material.set_shader_parameter("jump", floorf(player.current_animation_position * 5))
	_turn_to(Vector2(look_yaw_deg, look_pitch_deg))
	_screen.reveal(readouts)
	focus_marks.visible = feed_status == 3
	status.visible = feed_status > 0
	if feed_status > 0:
		reading.text = ["", "NO SYNC", "SYNC", "FOCUS"][feed_status]
		steps.queue_redraw()

func _turn_to(offset: Vector2) -> void:
	var turn := offset - _applied
	if turn != Vector2.ZERO:
		_view.renderer.free_orbit(turn.x, turn.y)
	_applied = offset

func finish() -> void:
	if not visible:
		return
	player.stop()
	_turn_to(Vector2.ZERO)
	effect.hide()
	hide()
	_screen.enter()
	finished.emit()

func _draw_steps() -> void:
	var lit: int = [0, 1, 3, 4][feed_status]
	for i in 5:
		steps.draw_rect(Rect2(i * 11, 0, 7, 7), Color(Color.WHITE, 1.0 if i < lit else 0.28))

func _draw_focus() -> void:
	for x in [0, 1]:
		for y in [0, 1]:
			var corner := Vector2(x, y) * (focus_marks.size - Vector2.ONE)
			var across := corner + Vector2(27 * (1 - 2 * x), 0)
			var down := corner + Vector2(0, 27 * (1 - 2 * y))
			focus_marks.draw_polyline(PackedVector2Array([across, corner, down]), Color.BLACK, 4)
			focus_marks.draw_polyline(PackedVector2Array([across, corner, down]), Color.WHITE, 2)
