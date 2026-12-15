extends Control
## O2, in the shell's 1920 × 1080 UI coordinates. Brackets draw behind the plates.
const Tape := preload("res://ui/drone_tape.gd")
const Chrome := preload("res://ui/neon/fonts/chrome_keycap.tres") # chrome with zero added spacing
const Pixel := preload("res://ui/neon/fonts/text.tres")
const Words := preload("res://ui/colony/colony_words.gd")
const ColonistRow := preload("res://ui/colonists/colonist_page_row.gd")
const Inspect := preload("res://ui/inspect_panel.gd")
const View := preload("res://world/world_view.gd")
const EDGE := 40.0
const GAP := 24.0
const METRES := 0.125
const DIM := 0.68
const HINT_SECONDS := 8.0

var ink := Color("#42C5F8"):
	set(value):
		ink = value
		modulate = ink
var ai_name := ""
var shell
var selected := -1
var opened := false
enum Parts { NONE, SYSTEM, CLOCK, FLIGHT, ALL }
var _parts := Parts.ALL
var hints_left := 0.0
var height_value: Label
var speed_value: Label
var system_name: Label
var day: Label
var time: Label
var paused: Label
var height_unit: Label
var speed_unit: Label
var species: Label
var activity: Label
var notice_label: Label
var _read_in := 0.0
var _key_font: FontVariation
var mark: ColorRect
var clock: ColorRect
var flight: ColorRect
var tape := Tape.new()
var steps := Control.new()
var hints: ColorRect
var notice: ColorRect
var tag: ColorRect
var brackets := Rect2()
var _leader := Rect2()
var _facts := {}
var _rule := ColorRect.new()
var _fact_labels := {}
var _step_count := 0
var _last_frame := -1
var _picture_bounds := Rect2()

func _ready() -> void:
	mouse_filter = MOUSE_FILTER_IGNORE
	set_anchors_and_offsets_preset(PRESET_FULL_RECT)
	modulate = ink
	_key_font = preload("res://ui/neon/fonts/chrome_negative.tres").duplicate()
	_key_font.variation_opentype = _key_font.variation_opentype.merged({Gridlite.tag("ELSH"): 3.0}, true)
	_key_font.set_meta("dot_back", 900.0)
	_key_font.set_meta("dot_rect", 900.0)
	mark = _plate("System")
	_label(mark, "CUBEOS", Chrome, 26, DIM)
	system_name = _label(mark, "")
	_label(mark, "DRONE")
	clock = _plate("Clock")
	day = _label(clock, "", Chrome, 26, DIM)
	time = _label(clock, "")
	paused = _label(clock, "PAUSED")
	var unit_font: FontVariation = Chrome.duplicate()
	unit_font.spacing_glyph = 1 # .oled .u, with dot_fill_spacing on the label
	flight = _plate("Flight")
	height_value = _label(flight, "")
	height_unit = _label(flight, " m", unit_font, 26, DIM)
	flight.add_child(tape)
	tape.size = Vector2(440, 44)
	tape.mouse_filter = MOUSE_FILTER_IGNORE
	tape.clip_contents = true
	for point in Tape.POINTS:
		_label(tape, point)
	speed_value = _label(flight, "")
	speed_unit = _label(flight, " m/s", unit_font, 26, DIM)
	steps.mouse_filter = MOUSE_FILTER_IGNORE
	steps.size = Vector2(51, 7)
	steps.draw.connect(_draw_steps)
	flight.add_child(steps)
	hints = _plate("Hints")
	var first := _hint_row(6, ["W", "A", "S", "D", "Fly", "Space", "Up", "Ctrl", "Down", "Shift", "Fast"])
	var second := _hint_row(50, ["Wheel", "Speed", "Right drag", "Turn", "C", "View", "V", "or", "Home", "Orbit view"])
	hints.size = Vector2(maxf(first.size.x, second.size.x) + 28, 100)
	for row in [first, second]:
		row.position.x = roundf((hints.size.x - row.size.x) / 2)
	notice = _plate("Notice")
	notice_label = _label(notice, "", Pixel, 18)
	tag = _plate("Picked")
	species = _label(tag, "")
	activity = _label(tag, "", Pixel, 18)
	_rule.mouse_filter = MOUSE_FILTER_IGNORE
	tag.add_child(_rule)
	for key in ["Age", "Energy", "Fullness", "Group"]:
		_fact_labels[key] = [_label(tag, key.to_upper(), Chrome, 26, DIM), _label(tag, "", Pixel, 21)]
	hide()

func _plate(title: String) -> ColorRect:
	var plate := ColorRect.new()
	plate.name = title
	plate.color = Color(0, 0, 0, 0.85)
	plate.mouse_filter = MOUSE_FILTER_IGNORE
	add_child(plate)
	return plate

func _label(parent: Control, words: String, font: Font = Chrome, px := 26, alpha := 1.0) -> Label:
	var l := Label.new()
	l.mouse_filter = MOUSE_FILTER_IGNORE
	l.add_theme_font_override("font", font)
	l.add_theme_font_size_override("font_size", px)
	l.add_theme_color_override("font_color", Color.WHITE)
	l.add_theme_color_override("font_shadow_color", Color.TRANSPARENT)
	l.add_theme_constant_override("outline_size", 0)
	l.add_theme_constant_override("dot_fill_spacing", 1)
	l.add_theme_constant_override("dot_min_gap", 0)
	l.text = words
	l.modulate.a = alpha
	parent.add_child(l)
	l.reset_size()
	return l

func _hint_row(y: float, tokens: Array) -> Control:
	var row := Control.new()
	row.mouse_filter = MOUSE_FILTER_IGNORE
	hints.add_child(row)
	row.position.y = y
	var x := 0.0
	for word: String in tokens:
		var key := word in ["W", "A", "S", "D", "Space", "Ctrl", "Shift", "Wheel", "Right drag", "C", "V", "Home"]
		var l := _label(row, " " + word + " " if key else word, _key_font if key else Pixel, 26 if key else 18)
		if not key:
			x += 2 if word == "or" else 4
			l.modulate.a = DIM if word == "or" else 1.0
		x = _place(l, x, 22)
		row.size.x = x
		x += 8 if key else (10 if word == "or" else 28)
	return row

func _place(item: Control, x: float, middle: float) -> float:
	item.position = Vector2(roundf(x), roundf(middle - item.size.y / 2))
	return x + item.size.x

func _words(l: Label, value: String) -> void:
	if l.text != value:
		l.text = value
		l.reset_size()

## Cinematic reveal in reading order. Normal drone entry enables all parts.
func reveal(parts: Parts) -> void:
	_parts = parts
	mark.visible = parts >= Parts.SYSTEM
	clock.visible = parts >= Parts.CLOCK and (shell.top_bar.clock_text != "" or shell.player_paused)
	flight.visible = parts >= Parts.FLIGHT
	hints.visible = parts == Parts.ALL and hints_left > 0
	if parts != Parts.ALL:
		notice.hide()

func enter() -> void:
	hints_left = HINT_SECONDS
	reveal(Parts.ALL)
	pick(-1)

func pick(id: int) -> void:
	opened = id >= 0 and id == selected and not opened
	selected = id
	# SENSOR: the drone's sensor view looks for the picked animal at any range.
	if shell != null and shell.world_view != null and shell.world_view.renderer != null:
		shell.world_view.renderer.free_sensor_pick(id)
	_last_frame = -1
	_read_in = 0
	if id < 0:
		tag.hide()
		brackets = Rect2()
		_leader = Rect2()
		queue_redraw()

func _process(delta: float) -> void:
	hints_left = maxf(0, hints_left - delta)
	if not visible or shell == null:
		return
	_update_top()
	_update_flight()
	hints.visible = _parts == Parts.ALL and hints_left > 0
	hints.position = Vector2(roundf((size.x - hints.size.x) / 2), flight.position.y - GAP - hints.size.y)
	if _parts == Parts.ALL:
		_update_notice()
	if selected >= 0:
		_read_in -= delta
		if _read_in <= 0:
			_read_target()
			_read_in = Inspect.REFRESH_S
		_track_target()

func _top_row(plate: ColorRect) -> void:
	var x := 14.0
	for l in plate.get_children():
		if l.visible:
			x = _place(l, x, 20) + 18
	plate.size = Vector2(x - 18 + 14, 40)

func _update_top() -> void:
	_words(system_name, ai_name.to_upper())
	system_name.visible = ai_name != ""
	_top_row(mark)
	mark.position = Vector2(EDGE, EDGE)
	var bar = shell.top_bar
	var known: bool = bar.clock_text != ""
	day.visible = known
	time.visible = known
	paused.visible = shell.player_paused
	_words(day, "DAY %d" % bar.day)
	_words(time, bar.clock_text)
	clock.visible = _parts >= Parts.CLOCK and (known or shell.player_paused)
	_top_row(clock)
	clock.position = Vector2(size.x - EDGE - clock.size.x, EDGE)

func _update_flight() -> void:
	var view = shell.world_view
	var camera: Dictionary = view.renderer.free_camera()
	# Weather azimuth -80 from -Z is camera yaw 260 from +Z. East is heading 90.
	tape.set_heading(fposmod(float(camera.get("drawn_yaw", camera.get("yaw", 0))) - 170, 360))
	var speed: float = view.drone_velocity.length()
	_words(height_value, "%.1f" % (view.renderer.free_drone_height() * METRES))
	_words(speed_value, "%.1f" % (speed * METRES))
	var fraction := log(float(view.drone_speed) / View.DRONE_SPEED_MIN) / log(View.DRONE_SPEED_MAX / View.DRONE_SPEED_MIN)
	var count := clampi(1 + floori(fraction * 5), 1, 5)
	if count != _step_count:
		_step_count = count
		steps.queue_redraw()
	var x := 14.0
	for child in flight.get_children():
		x = _place(child, x, 25)
		if child == tape or child == height_unit:
			x += 22
		elif child == speed_unit:
			x += 14
		var dim := DIM if child == height_unit or child == speed_unit else 1.0
		child.modulate.a = dim * (0.55 if speed == 0 else 1.0)
	flight.size = Vector2(x + 14, 50)
	flight.position = Vector2(roundf((size.x - flight.size.x) / 2), size.y - EDGE - flight.size.y)

func _draw_steps() -> void:
	for i in 5:
		steps.draw_rect(Rect2(i * 11, 0, 7, 7), Color(Color.WHITE, 1.0 if i < _step_count else 0.28))

func _update_notice() -> void:
	var latest: Control = shell.notices.get_child(-1) if shell.notices.get_child_count() else null
	notice.visible = latest != null and shell.notices.visible
	if not notice.visible:
		return
	var l: Label = notice_label
	var words: String = latest.get_node("Margin/Text").text
	# Clear of the flight plate, and of the key hints over it while they show (they are wider).
	var right := minf(flight.position.x, hints.position.x) if hints.visible else flight.position.x
	var width := minf(l.get_theme_font("font").get_string_size(words, HORIZONTAL_ALIGNMENT_LEFT, -1, 18).x,
			right - GAP - EDGE - 28)
	l.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	l.custom_minimum_size.x = ceilf(width)
	_words(l, words)
	l.reset_size()
	l.position = Vector2(14, 6)
	notice.size = l.size + Vector2(28, 12)
	notice.position = Vector2(EDGE, size.y - EDGE - notice.size.y)
	notice.modulate.a = latest.modulate.a

func _read_target() -> void:
	var reply = shell.session.query("animal", {"id": selected})
	var body = reply.get("animal") if reply is Dictionary else null
	if not body is Dictionary:
		pick(-1)
		return
	var colonist: Dictionary = shell.colony._colonist(selected)
	var title: String = body.get("label", "")
	var line := "%s · %s" % [str(body.get("stage", "")).capitalize(), body.get("activity", body.get("state", ""))]
	if not colonist.is_empty() or body.get("species") == "colonist":
		title = colonist.get("name", Words.who(selected))
		line = ColonistRow.doing(colonist) if not colonist.is_empty() else str(body.get("activity", ""))
		_facts = {}
	else:
		_facts = {"Age": Inspect._duration(body.age_s) + " of " + Inspect._duration(body.lifespan_s),
				"Energy": "%.3f" % body.energy, "Fullness": "%d %%" % int(100.0 * body.fullness),
				"Group": "#%s" % body.pack if body.get("pack") != null else "none"}
	_words(species, title.to_upper())
	_words(activity, line)
	_layout_facts()

func _layout_facts() -> void:
	var w := maxf(species.size.x, activity.size.x)
	_place(species, 14, 25)
	_place(activity, 14, 56)
	var y := 68.0
	_rule.visible = opened and not _facts.is_empty()
	for key in _fact_labels:
		var labels: Array = _fact_labels[key]
		for l in labels:
			l.visible = _rule.visible
		if _rule.visible:
			_words(labels[1], _facts[key])
			w = maxf(w, labels[0].size.x + 22 + labels[1].size.x)
	if _rule.visible:
		_rule.position = Vector2(14, y + 8)
		_rule.size = Vector2(w, 2)
		y += 18
		for labels in _fact_labels.values():
			_place(labels[0], 14, y + 17)
			_place(labels[1], 14 + w - labels[1].size.x, y + 17)
			y += 34
	tag.size = Vector2(w + 28, y + 6)

func _track_target() -> void:
	var view = shell.world_view
	var box := Rect2()
	if selected >= 0 and view.frame_free and view.raster_size.x > 0:
		if _last_frame != view.frames_shown:
			_picture_bounds = view.renderer.free_animal_bounds(selected)
			_last_frame = view.frames_shown
		if _picture_bounds.has_area():
			var into_ui: Transform2D = get_global_transform().affine_inverse() * view.get_global_transform()
			var stretch: Vector2 = view.size / Vector2(view.raster_size)
			box = (into_ui * Rect2(_picture_bounds.position * stretch, _picture_bounds.size * stretch)).grow(12)
	if not Rect2(Vector2.ZERO, size).intersects(box) or not box.has_area():
		box = Rect2()
	if brackets != box:
		brackets = box
		queue_redraw()
	tag.visible = box.has_area()
	if not tag.visible:
		return
	var obstacles := [mark, clock, flight, hints, notice]
	var at := Vector2.INF
	var right := true
	for side in [1, -1]:
		var x: float = box.end.x + 40 if side == 1 else box.position.x - 40 - tag.size.x
		if x < EDGE or x + tag.size.x > size.x - EDGE:
			continue
		# Keep the mock-up's six-pixel steps, even for bodies starting above the picture.
		var y := box.position.y + maxf(0, ceilf((EDGE - box.position.y) / 6)) * 6
		var last := minf(size.y - EDGE - tag.size.y, maxf(y, box.end.y - 38))
		at = _first_clear(x, y, last, obstacles)
		if at.is_finite():
			right = side == 1
			break
	if not at.is_finite():
		# A close-up may fill both sides. Keep the plate on screen even then, as
		# close as possible to the mock-up's forced right-hand position.
		var x := clampf(box.end.x + 40, EDGE, size.x - EDGE - tag.size.x)
		var last := size.y - EDGE - tag.size.y
		var y := clampf(box.position.y, EDGE, last)
		at = _first_clear(x, y, last, obstacles)
		if not at.is_finite():
			at = _first_clear(x, EDGE, y, obstacles)
		if not at.is_finite():
			return
	tag.position = at
	var end := at.x if right else at.x + tag.size.x
	var start := clampf(box.end.x if right else box.position.x, end - 40, end + 40)
	var leader := Rect2(minf(start, end), at.y + 24, absf(end - start), 2)
	if leader != _leader:
		_leader = leader
		queue_redraw()

func _first_clear(x: float, y: float, last: float, obstacles: Array) -> Vector2:
	while y <= last:
		var at := Vector2(x, y)
		if _clear(Rect2(at, tag.size), obstacles):
			return at
		y += 6
	return Vector2.INF

func _clear(candidate: Rect2, obstacles: Array) -> bool:
	for other in obstacles:
		if other.visible and candidate.intersects(other.get_rect().grow(GAP)):
			return false
	return true

func _draw() -> void:
	if not brackets.has_area():
		return
	var lines: Array[Rect2] = [_leader]
	for right in [false, true]:
		for bottom in [false, true]:
			var x := brackets.end.x if right else brackets.position.x
			var y := brackets.end.y if bottom else brackets.position.y
			lines.append(Rect2(x - 20 if right else x, y - 2 if bottom else y, 20, 2))
			lines.append(Rect2(x - 2 if right else x, y - 20 if bottom else y, 2, 20))
	for rect in lines:
		draw_rect(rect.grow(1), Color.BLACK)
	for rect in lines:
		draw_rect(rect, Color.WHITE)
