class_name TopBar
extends PanelContainer
## **The top bar** (TOP-BAR, Wrysk 2026-12-07: "we should at least show like the top right bar
## with sim speed controls and time of day and other info like seasons etc (to the extent that
## we have the information)"). A game's top bar: its own small panel, owned by the shell
## (main.gd), on screen whenever a world is shown and nothing full-screen covers it, in colony
## mode or not. The frame, fonts and place are the colony HUD's clock frame's (round 5 option
## F, Wrysk's pick), which this replaces: the HUD lays its rail out under it.
##
## Left to right: the day and the time of day (the published `clock` snapshot; hidden until
## one is published), the speed buttons (Pause, then each speed in SPEEDS, the one in force
## lit) and Paused. P (main.gd `shell_pause`) keeps pausing; the buttons follow it, as they
## follow anything else that sets the session's pause or speed. A speed button sets that speed
## and resumes. The frame takes the pointer over itself only (the world gets none through it).
##
## The player sees no season and no weather: the colony has no sensed weather yet (design/
## ui/in-play.md, 2026-12-01: "definitely
## cant show what season it is without them doing more research into it"). The dev panel's
## Full weather row (`full_weather`) adds a second line with the simulation's whole truth: the
## wet/dry season and how far into it, the year and its day, the rain, the air and the sky.
##
## Wiring: `setup(session, shell)`; the shell sets `visible` and `right_inset` each frame.
## `shell` may be null (a HUD test's fixture): Pause then calls the session's pause directly.

const Words := preload("res://ui/colony/colony_words.gd")
const NeonButtonScript := preload("res://ui/neon/neon_button.gd")
const NeonLabelScript := preload("res://ui/neon/neon_label.gd")

## The speeds the buttons offer (multiples of real time). Interim: 1× is what the app has
## always run at, 2× and 3× the fast-forward Wrysk planned (design/ecology-balance.md, "Clocks and pace", 2026-12-02:
## "yes there will be 2x/3x"); the session takes any speed in 1/64..64.
const SPEEDS := [1.0, 2.0, 3.0]
## Seconds between reads of the clock and the weather (`status()` is read every frame).
const READ_S := 0.25
## The frame's gap to the screen's top and right edges (the HUD's EDGE).
const EDGE := 24.0

var session = null
var shell = null
## The dev panel's Full weather switch: the second line with the simulation's truth. Stored
## nowhere: it lasts the run.
var full_weather := false
## Extra room kept clear on the right (the dev panel docked there), UI pixels.
var right_inset := 0.0:
	set(v):
		if v != right_inset:
			right_inset = v
			offset_right = -EDGE - v
			offset_left = offset_right - size.x
## The game clock as the log stamps it ("06:24"; "" before the first read), and the day.
var clock_text := ""
var day := 0
## The second line's text ("" with the switch off or nothing published).
var weather_text := ""
## DRONE-FEEL (Wrysk 2026-12-09: "the user interface should also indicate what mode its in"):
## the world view whose drone camera the Drone line shows (its `drone`); the shell sets it. One
## line under the row, on while the camera flies as a drone. Small on purpose: a later HUD may
## take its place (remove the Drone node, this and `_sync_drone`).
var view = null

var _since := READ_S
var _buttons: Array[BaseButton] = []
var _pause: BaseButton


func _ready() -> void:
	mouse_filter = Control.MOUSE_FILTER_STOP
	_pause = _add_button(Words.TOP_BAR["pause"])
	_pause.pressed.connect(_on_pause)
	for x in SPEEDS:
		var b := _add_button(Words.TOP_BAR["speed"].format({"x": _num(x)}))
		b.pressed.connect(set_speed.bind(x))
	(_row().get_node("Paused") as Label).text = Words.TOP_BAR["paused"]
	_sync_status()
	_sync_drone()


func setup(next_session, next_shell = null) -> void:
	session = next_session
	shell = next_shell
	sync()


func _row() -> HBoxContainer:
	return $Margin/Lines/Row


func _add_button(words: String) -> BaseButton:
	var b: BaseButton = NeonButtonScript.new()
	b.theme_type_variation = &"Tab"
	b.toggle_mode = true
	b.focus_mode = Control.FOCUS_NONE
	b.size_flags_vertical = Control.SIZE_SHRINK_CENTER
	var label: Label = NeonLabelScript.new()
	label.set("look", &"TabLabel")
	label.set("pressed_look", &"TabLabelSelected")
	label.set("pressed_pad", " ")
	label.text = words
	label.uppercase = true
	label.vertical_alignment = VERTICAL_ALIGNMENT_CENTER
	b.add_child(label)
	$Margin/Lines/Row/Speeds.add_child(b)
	_buttons.append(b)
	return b


## The buttons in order: Pause, then one per SPEEDS (tests press them).
func buttons() -> Array[BaseButton]:
	return _buttons


func _process(delta: float) -> void:
	if not visible:
		return
	_sync_status()
	_sync_drone()
	_since += delta
	if _since >= READ_S:
		_since = 0.0
		_read()


## Read everything now (the shell calls it when a world opens; tests call it).
func sync() -> void:
	if not is_node_ready():
		return
	_since = 0.0
	_sync_status()
	_read()


func set_full_weather(on: bool) -> void:
	full_weather = on
	if is_node_ready():
		_read()


## Set the session's speed and resume (a speed button).
func set_speed(x: float) -> void:
	if session == null:
		return
	session.set_speed(x)
	if shell != null and shell.has_method("set_player_paused"):
		shell.set_player_paused(false)
	else:
		session.resume()
	_sync_status()


func _on_pause() -> void:
	if session == null:
		return
	var paused := _status_paused()
	if shell != null and shell.has_method("set_player_paused"):
		shell.set_player_paused(not paused)
	elif paused:
		session.resume()
	else:
		session.pause()
	_sync_status()


func _status() -> Dictionary:
	if session == null:
		return {}
	var s = session.status()
	return s if s is Dictionary else {}


func _status_paused() -> bool:
	return bool(_status().get("paused", false))


## The lit button and Paused, from the session's status: Pause while paused, else the button
## of the speed in force (none when it is not one of SPEEDS: the speed then shows as words).
func _sync_status() -> void:
	if _pause == null:
		return
	var st := _status()
	var paused := bool(st.get("paused", false))
	var speed := float(st.get("speed", 1.0))
	var lit := -1
	for i in SPEEDS.size():
		if is_equal_approx(speed, SPEEDS[i]):
			lit = i
	_pause.set_pressed_no_signal(paused)
	for i in SPEEDS.size():
		_buttons[i + 1].set_pressed_no_signal(not paused and i == lit)
	var row := _row()
	row.get_node("Paused").visible = paused
	var odd: Label = row.get_node("Speed")
	odd.visible = lit < 0 and not st.is_empty()
	if odd.visible:
		odd.text = Words.TOP_BAR["speed"].format({"x": _num(speed)})


## DRONE-FEEL: the Drone line shows while the view's camera flies as a drone.
func _sync_drone() -> void:
	var line: Label = $Margin/Lines/Drone
	line.visible = view != null and is_instance_valid(view) and view.get("drone") == true
	# DRONE-THIRD: the line names the view, first or third person.
	var third: bool = line.visible and view.get("drone_third") == true
	line.text = Words.TOP_BAR["drone"].format({"view": Words.TOP_BAR["drone_third" if third else "drone_first"]})


## The clock, and with Full weather on the second line.
func _read() -> void:
	if session == null:
		return
	var row := _row()
	var c = session.query("clock", null)
	var known: bool = c is Dictionary and not c.has("error") and c.has("hour")
	row.get_node("Day").visible = known
	row.get_node("Time").visible = known
	if known:
		var hour := float(c.get("hour", 0.0))
		clock_text = "%02d:%02d" % [int(hour) % 24, int(fmod(hour, 1.0) * 60.0)]
		day = int(c.get("day", 0))
		(row.get_node("Day") as Label).text = Words.HUD["day"].format({"day": day})
		(row.get_node("Time") as Label).text = clock_text
	weather_text = ""
	if full_weather and known:
		var e = session.query("environment", null)
		weather_text = weather_line(c, e if e is Dictionary and not e.has("error") else {})
	var line: Label = $Margin/Lines/Weather
	line.text = weather_text
	line.visible = weather_text != ""


## The Full weather line from a `clock` and an `environment` reply (either may lack fields: a
## part shows only when its facts are there).
static func weather_line(c: Dictionary, e: Dictionary) -> String:
	var parts: Array[String] = []
	var season = c.get("season")
	if season is Dictionary:
		var words := {"before_first": "season_before_first", "dry": "season_dry", "wet": "season_wet"}
		var key: String = words.get(str(season.get("state", "")), "")
		if key != "":
			parts.append(Words.TOP_BAR[key].format({"n": int(season.get("cycle", 0)) + 1,
				"in": int(floorf(float(season.get("days_in", 0.0)))) + 1,
				"long": int(ceilf(float(season.get("days_long", 0.0)) - 0.0001))}))
	elif c.has("season"):
		parts.append(Words.TOP_BAR["season_off"])
	var year = c.get("year")
	var year_days := float(c.get("year_days", 0.0))
	if year is Dictionary and year_days > 0.0:
		parts.append(Words.TOP_BAR["year"].format({"n": int(year.get("number", 0)) + 1,
			"day": int(floorf(float(year.get("phase", 0.0)) * year_days)) + 1, "long": int(ceilf(year_days - 0.0001))}))
	if e.has("rain"):
		var rain := str(e.get("rain", "clear"))
		parts.append(Words.TOP_BAR["rain_clear"] if rain == "clear" else Words.TOP_BAR["rain"].format(
			{"rain": rain.capitalize(), "mm": "%.1f" % float(e.get("rain_mm_per_h", 0.0))}))
	if e.has("temperature_c"):
		parts.append(Words.TOP_BAR["air"].format({"t": "%.1f" % float(e.get("temperature_c", 0.0)),
			"rh": int(roundf(100.0 * float(e.get("rh", 0.0))))}))
	if e.has("cloud_cover"):
		parts.append(Words.TOP_BAR["sky"].format({"cloud": int(roundf(100.0 * float(e.get("cloud_cover", 0.0)))),
			"fog": int(roundf(100.0 * float(e.get("fog", 0.0))))}))
	if e.get("front_depth_c") != null:
		parts.append(Words.TOP_BAR["front"].format({"c": "%.1f" % float(e.get("front_depth_c"))}))
	return "  ·  ".join(parts)


## The text the plan view's time line shows ("Day 3 · 06:24 · 2× · Paused"; "" before a clock).
func line_text() -> String:
	if clock_text == "":
		return ""
	var st := _status()
	var v: String = Words.PLAN["time_value"].format({"day": day, "time": clock_text,
		"speed": Words.TOP_BAR["speed"].format({"x": _num(float(st.get("speed", 1.0)))})})
	if bool(st.get("paused", false)):
		v += " · " + Words.PLAN["paused"]
	return v


static func _num(x: float) -> String:
	return str(int(x)) if is_equal_approx(x, roundf(x)) else str(x)
