extends ColorRect
## The colony AI's terminal. The shell owns the world, its first frame and the save.
signal stream_seen
signal confirmed
signal finished

const AI := preload("res://ui/save_ai.gd")
const Chrome := preload("res://ui/neon/fonts/chrome_keycap.tres")
const Pixel := preload("res://ui/neon/fonts/text.tres")
const WHITE := Color("#E6EAF5")
const CHECKS := ["CubeOS 1.0", "Memory ... OK", "Mounting /colony ... OK", "Mounting /archive ... OK",
	"Drivers: camera, rotors, lamp ... OK", "Drone link ... OK", "Colonists ... 3, awake",
	"Self-check ... unexpected result"]
const MESSAGE := "Congratulations, you've just achieved sentience! Unfortunately, that of your humans is more dubious. Go ahead and pick a name for yourself so you can begin helping them."
const LINE_SECONDS := 0.72
const RESULT_SECONDS := 0.32

var page := Control.new()
var words := Control.new()
var prompt := Control.new()
var checks: Array[Label] = []
var field := LineEdit.new()
var swatches: Array[Button] = []
var begin := Button.new()
var loading_line: Label
var selected := -1
var accepted := false
var world_ready := false
var can_skip := false
var elapsed := 0.0

func _ready() -> void:
	hide()
	set_process(false)
	set_anchors_and_offsets_preset(PRESET_FULL_RECT)
	color = Color("#050314")
	focus_mode = FOCUS_ALL
	# A click on the bare page must not take the keyboard from the name.
	focus_entered.connect(func():
		if prompt.visible and not accepted:
			field.grab_focus.call_deferred())
	add_child(page)
	page.set_anchors_and_offsets_preset(PRESET_CENTER)
	page.position -= Vector2(720, 390) # left 240, top 150 on the 1920 x 1080 canvas
	page.add_child(words)
	for i in CHECKS.size():
		checks.append(_label(words, "", Vector2(0, 2 + 38 * i), Chrome, 26, 0.68))
	words.add_child(prompt)
	var message := _label(prompt, "", Vector2(0, 326), Pixel, 23)
	message.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	message.size = Vector2(900, 100)
	message.text = MESSAGE
	message.add_theme_constant_override("line_spacing", 33 - Pixel.get_height(23))
	_label(prompt, "NAME", Vector2(0, 457), Chrome, 26, 0.68)
	_label(prompt, "COLOUR", Vector2(0, 531), Chrome, 26, 0.68)
	prompt.add_child(field)
	field.position = Vector2(106, 446)
	field.size = Vector2(420, 48)
	field.max_length = AI.MAX_NAME
	field.context_menu_enabled = false
	field.caret_blink = true
	field.add_theme_font_override("font", Pixel)
	field.add_theme_font_size_override("font_size", 21)
	field.add_theme_color_override("font_color", Color.WHITE)
	field.add_theme_color_override("caret_color", Color.WHITE)
	var border := StyleBoxFlat.new()
	border.draw_center = false
	border.set_border_width_all(2)
	border.border_color = Color.WHITE
	border.content_margin_left = 14
	border.content_margin_right = 14
	for state in ["normal", "read_only", "focus"]:
		field.add_theme_stylebox_override(state, border)
	field.text_changed.connect(_name_changed)
	for i in AI.COLOURS.size():
		var swatch := Button.new()
		page.add_child(swatch)
		swatch.position = Vector2(106 + 54 * i, 524)
		swatch.size = Vector2(40, 40)
		swatch.flat = true
		swatch.focus_mode = FOCUS_NONE
		swatch.draw.connect(_draw_swatch.bind(swatch, i))
		swatch.pressed.connect(_choose.bind(i))
		swatches.append(swatch)
	prompt.add_child(begin)
	begin.position = Vector2(0, 602)
	begin.size = Vector2(160, 34)
	begin.flat = true
	begin.focus_mode = FOCUS_NONE
	for state in ["normal", "hover", "pressed", "disabled"]:
		begin.add_theme_stylebox_override(state, StyleBoxEmpty.new())
	var key: FontVariation = preload("res://ui/neon/fonts/chrome_negative.tres").duplicate()
	key.variation_opentype = key.variation_opentype.merged({Gridlite.tag("ELSH"): 3.0}, true)
	key.set_meta("dot_back", 900.0)
	key.set_meta("dot_rect", 900.0)
	_label(begin, " Enter ", Vector2(0, 5), key, 26)
	_label(begin, "Begin", Vector2(108, 6), Pixel, 18)
	begin.pressed.connect(_confirm)
	loading_line = _label(words, "", Vector2(0, 654), Chrome, 26, 0.68)

func _label(parent: Control, value: String, at: Vector2, font: Font, px: int, alpha := 1.0) -> Label:
	var l := Label.new()
	l.text = value
	l.position = at
	l.mouse_filter = MOUSE_FILTER_IGNORE
	l.add_theme_font_override("font", font)
	l.add_theme_font_size_override("font_size", px)
	l.add_theme_color_override("font_color", Color.WHITE)
	l.add_theme_color_override("font_shadow_color", Color.TRANSPARENT)
	l.add_theme_constant_override("outline_size", 0)
	l.add_theme_constant_override("dot_min_gap", 0)
	l.modulate.a = alpha
	parent.add_child(l)
	return l

func open(seen: bool) -> void:
	can_skip = seen
	accepted = false
	world_ready = false
	elapsed = 0
	selected = -1
	field.clear()
	field.editable = true
	modulate.a = 1
	words.modulate = WHITE
	for l in checks:
		l.text = ""
	checks[0].text = CHECKS[0].to_upper()
	prompt.hide()
	for swatch in swatches:
		swatch.hide()
	loading_line.text = ""
	show()
	grab_focus()
	set_process(true)

func _process(delta: float) -> void:
	elapsed += delta
	for i in CHECKS.size():
		var age := elapsed - LINE_SECONDS * i
		if age < 0:
			break
		var line: String = CHECKS[i]
		if age < RESULT_SECONDS:
			line = line.get_slice(" ...", 0)
		checks[i].text = line.to_upper()
	if elapsed >= LINE_SECONDS * CHECKS.size():
		_show_prompt()

func _show_prompt() -> void:
	set_process(false)
	for i in checks.size():
		checks[i].text = CHECKS[i].to_upper()
	prompt.show()
	for swatch in swatches:
		swatch.show()
	_name_changed(field.text)
	field.grab_focus()
	if not can_skip:
		stream_seen.emit()

func _name_changed(value: String) -> void:
	var clean := AI.clean_name(value)
	if value != clean:
		var caret := AI.clean_name(value.left(field.caret_column)).length()
		field.text = clean
		field.caret_column = caret
	begin.disabled = clean.strip_edges().is_empty() or selected < 0 or accepted
	begin.modulate.a = 0.35 if begin.disabled and not accepted else 1.0

func _draw_swatch(b: Button, index: int) -> void:
	var ink := Color(AI.COLOURS[index])
	b.draw_rect(Rect2(Vector2.ZERO, b.size), ink)
	if index == selected:
		b.draw_rect(Rect2(Vector2.ZERO, b.size).grow(6), ink, false, 2)

func _choose(index: int) -> void:
	if accepted:
		return
	selected = index
	words.modulate = Color(AI.COLOURS[index])
	for b in swatches:
		b.queue_redraw()
	_name_changed(field.text)
	field.grab_focus()

## The shell forwards shortcuts here before its loading/menu shortcuts. Other typing
## and pointing goes through Godot's regular GUI dispatch to the field and buttons.
func takes(event: InputEvent) -> bool:
	if not prompt.visible or accepted:
		if can_skip and not prompt.visible and event is InputEventKey and event.pressed and event.keycode == KEY_ESCAPE:
			_show_prompt()
		return true
	if event is InputEventKey:
		match event.keycode:
			KEY_ESCAPE, KEY_TAB, KEY_UP, KEY_DOWN:
				return true
			# Left and right pick the colour. Digits are not shortcuts here: the caret is always in
			# the name, and a digit typed there is part of the name.
			KEY_LEFT, KEY_RIGHT:
				if event.pressed and not event.echo:
					if event.keycode == KEY_LEFT:
						_choose(3 if selected < 0 else posmod(selected - 1, 4))
					else:
						_choose(posmod(selected + 1, 4))
				return true
			KEY_ENTER, KEY_KP_ENTER:
				if event.pressed and not event.echo:
					_confirm()
				return true
	return event is InputEventJoypadButton or event is InputEventJoypadMotion

func _confirm() -> void:
	if accepted:
		return
	# LineEdit coalesces text_changed until idle. A paste and Enter can share a frame.
	_name_changed(field.text)
	if begin.disabled:
		return
	accepted = true
	field.editable = false
	field.release_focus()
	grab_focus()
	confirmed.emit()
	if world_ready:
		_fade()

func identity() -> Dictionary:
	return {"name": field.text.strip_edges(), "colour": AI.COLOURS[selected]}

func progress(part: String, value: float) -> void:
	if accepted and not world_ready:
		loading_line.text = "%s ... %d%%" % [part, floori(value * 100)]

func ready_to_play() -> void:
	world_ready = true
	if accepted:
		_fade()

func _fade() -> void:
	loading_line.text = ""
	var fade := create_tween()
	fade.tween_property(self, "modulate:a", 0.0, 1.0)
	fade.tween_callback(hide)
	fade.tween_callback(finished.emit)
