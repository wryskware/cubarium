class_name PlanView
extends Control
## **The plan view** (PLAN-VIEW): the colonists' AI's model of the world, where all building and
## all beacon placing happens (Wrysk, design/direction.md "Building and beacons from the cyber
## view"). Its layout is Wrysk's pick, round 5's plan view option C, "cyber-native frames"
## (design/ui/design-language.md, "The plan view uses cyber-native frames"): translucent bracket
## frames on the 82 % backing, the tabs along the top with Leave plan view, the tool list on the
## left, the picked tool's settings on the right under the telemetry, the AI log's last lines at
## the bottom. The scanner corner is not designed and is left out.
##
## The picture behind it is the render core's plan mode (`WorldView.set_plan_mode`): unbuilt
## blueprint, planned and designated cells amber, blocked red, the highlight white. This view
## sets the highlight: the armed tool's preview, a picked beacon's or order's cells.
##
## Owned by the colony HUD (colony_hud.gd): it opens and closes it, hands it the pointer and
## keys first while it is open, and shares its colony read, its AI log and its edits. Three tabs:
## - **Build**: the buildings (store, shelter, hunter's rack, latrine, dirt pile; workbench
##   locked) and the plan pieces (wall, floor, fill, door, dig). Arming one previews it at the
##   pointer (a blueprint through `blueprint_preview`, a plan piece's box as computed here); a
##   click places a building, a drag a plan piece; a red refusal tag shows the sim's words.
## - **Beacons**: fell, gather or hunt; radius, Until, crew and priority. A click places one; a
##   click on a beacon picks it to edit (`beacon_set`) or remove (`cancel`).
## - **Orders**: every open order and plan with its state and dots; picking one highlights its
##   cells white (`order_cells`) and offers its priority and Cancel.

const Words := preload("res://ui/colony/colony_words.gd")
const Bindings := preload("res://ui/colony/colony_bindings.gd")
const Dev := preload("res://ui/colony/colony_dev.gd")
const Log := preload("res://ui/colony/colony_log.gd")
const TagScene := preload("res://ui/colony/plan_tag.tscn")

## Which treatment the render core draws the plan view in. Wrysk, 2026-11-26: "i like C with but
## with a bit more of the shading from B" = the dark solid forms; how much of the volumetric
## treatment's shading it takes is being shown in options.
@export_enum("minimal", "volumetric", "solid") var treatment := "solid"

@export_group("Plan pieces")
## A wall's height in cells (the shelter's headroom knob's default, `dig.shelter.headroom`).
@export_range(1, 64, 1) var wall_rows := 8
## A door's width and height in cells.
@export_range(1, 16, 1) var door_width := 2
@export_range(1, 64, 1) var door_rows := 8
## The most cells a preview highlights.
@export_range(1, 100000, 1) var preview_max := 4096

@export_group("Beacons")
## The radius and crew stops (round 5's), and the Until amounts.
@export var radius_stops := PackedInt32Array([4, 8, 12, 16, 24])
@export var crew_stops := PackedInt32Array([1, 2, 3, 4, 6])
@export var until_stored := 20
@export var until_done := 5
## A click this close (px) to a beacon's marker picks it.
@export var beacon_pick_px := 28.0

@export_group("Colours")
@export var pending_color := Color("#FFB547")
@export var live_color := Color("#42C5F8")
@export var bad_color := Color("#FF4F6E")
@export var quiet_color := Color("#A595D8")

## The tag over the pointer and the red refusal stay this long (s).
const HINT_S := 2.5
## The data reads while open (buildings, plan) every this many seconds.
const READ_S := 0.5
## The log's last lines shown.
const LOG_LINES := 3
## Tags sit this far (px) up and left of their thing's point.
const TAG_LIFT := Vector2(-16, -24)

const BUILDINGS := ["store", "shelter", "rack", "latrine", "pile", "bench"]
const PIECES := ["wall", "floor", "fill", "door", "dig"]
const BEACON_JOBS := ["fell", "gather", "hunt"]
const FILTERS := ["all", "plans", "beacons", "stuck"]
## The sim's building kind per tool.
const KIND := {"store": "store", "shelter": "shelter", "rack": "hunters_rack", "latrine": "latrine"}
## The materials each tool takes (none: no arrow), by the sim's names.
const TOOL_MATERIALS := {
	"shelter": ["timber", "stone", "earth"],
	"wall": ["soil", "timber", "stone", "earth"],
	"floor": ["soil", "timber", "stone", "earth"],
	"fill": ["soil", "timber", "stone", "earth"],
}

var hud = null
var session = null
var view = null
var is_open := false
var tab := "build"
## The armed tool ("" none): a building, a plan piece or a beacon job.
var tool := ""
## Per tool: its material (the sim's name) and the dots a new placement gets.
var materials := {"shelter": "timber", "wall": "timber", "floor": "timber", "fill": "soil"}
var dots := 3
## The new beacon's terms (stop indices and the Until's index).
var radius_index := 2
var crew_index := 2
var until_index := 0
## The picked beacon (−1 none), the picked order ({} none: {"what", "id", ...}) and the filter.
var picked_beacon := -1
var picked_order := {}
var filter := "all"
var _picked_terms := {}
var _beacon_choices := {}
## The pointer (HUD pixels; x < 0 off the world) and the cell under it.
var pointer := Vector2(-1, -1)
var pointer_pick := {}
var _pointer_outside_world := false
## A plan piece's drag: its press cell and face normal (null: none).
var drag_from = null
var drag_face := [0, 1, 0]
## What the white highlight shows now.
var highlight: Array[Vector3i] = []
var preview_error := ""
## The data reads: unbuilt blueprints, the plan's cells by piece, the picked thing's cells.
var buildings: Array = []
var pieces := {}
var picked_cells: Array = []

var _preview_ticket := -1
var _preview_asked := {}
var _preview_want := {}
var _buildings_ticket := -1
var _plan_ticket := -1
var _cells_ticket := -1
var _cells_for := -1
var _since := READ_S
var _refusal_left := 0.0
var _log_count := -1
## Blueprints placed with dots other than normal: building id -> dots, set on their Build orders
## once the buildings read lists them.
var _blueprint_dots := {}
var _tags := {}
var _order_rows: Array = []
var _rows_key := ""
var _pressed_at := Vector2.ZERO

var tabs := {}
var rows := {}
var menu_lists := {}


func _ready() -> void:
	mouse_filter = Control.MOUSE_FILTER_IGNORE
	visible = false
	for k in ["build", "beacons", "orders"]:
		var b: BaseButton = get_node("Head/Tabs/Margin/Strip/" + k.capitalize())
		tabs[k] = b
		b.pressed.connect(func(): set_tab(k))
	for k in ["build", "beacons", "orders"]:
		var l := get_node("Head/Tabs/Margin/Strip/%s/Label" % k.capitalize()) as Label
		l.text = Words.PLAN["tab_" + k]
		# The selected tab's lit plate (one space each side) goes on again over the new text.
		l.call("set_pressed_look", tabs[k].button_pressed)
	($Head/Title as Label).text = Words.PLAN["title"]
	($Head/Leave/Margin/Button/Content/Label as Label).text = " %s " % Words.PLAN["leave"]
	($Head/Leave/Margin/Button/Content/Keycap as Label).text = " %s " % Bindings.key_label("plan_view")
	$Head/Leave/Margin/Button.pressed.connect(_leave)
	menu_lists = {"build": $Menu/Margin/List/Build, "beacons": $Menu/Margin/List/Beacons, "orders": $Menu/Margin/List/Orders}
	($Menu/Margin/List/Build/BuildingsLabel as Label).text = Words.PLAN["buildings"]
	($Menu/Margin/List/Build/PiecesLabel as Label).text = Words.PLAN["pieces"]
	for k in BUILDINGS:
		rows[k] = $Menu/Margin/List/Build/Buildings.get_node(_row_name(k))
	for k in PIECES:
		rows[k] = $Menu/Margin/List/Build/Pieces.get_node(_row_name(k))
	for k in BEACON_JOBS:
		rows[k] = $Menu/Margin/List/Beacons.get_node(_row_name(k))
	for k in FILTERS:
		rows["f_" + k] = $Menu/Margin/List/Orders.get_node(_row_name(k))
	for k in rows:
		var row: BaseButton = rows[k]
		var name_key: String = k.substr(2) if k.begins_with("f_") else k
		row.set("text", Words.PLAN_TOOLS.get(name_key, name_key))
		if k.begins_with("f_"):
			row.toggled.connect(_on_filter_row.bind(name_key))
		else:
			row.toggled.connect(_on_tool_row.bind(k))
	for tab_name in Bindings.PLAN_KEYS:
		for k in Bindings.PLAN_KEYS[tab_name]:
			if rows.has(k) and not rows[k].get("locked"):
				rows[k].set("key", OS.get_keycode_string(int(Bindings.PLAN_KEYS[tab_name][k])))
	($Detail/Margin/List/Material/Label as Label).text = Words.PLAN["material"]
	($Detail/Margin/List/Radius/Label as Label).text = Words.PLAN["radius"]
	($Detail/Margin/List/Until/Label as Label).text = Words.PLAN["until"]
	($Detail/Margin/List/Crew/Label as Label).text = Words.PLAN["crew"]
	($Detail/Margin/List/Priority/Label as Label).text = Words.PLAN["priority"]
	($Detail/Margin/List/Priority/Keys/Down as Label).text = " %s " % Bindings.key_label("dots_down")
	($Detail/Margin/List/Priority/Keys/Up as Label).text = " %s " % Bindings.key_label("dots_up")
	$Detail/Margin/List/Material/Arrows.changed.connect(_on_material)
	$Detail/Margin/List/Radius/Slider.changed.connect(func(i: int): _on_beacon_term("radius", i))
	$Detail/Margin/List/Crew/Slider.changed.connect(func(i: int): _on_beacon_term("crew", i))
	$Detail/Margin/List/Until/Arrows.changed.connect(func(i: int): _on_beacon_term("until", i))
	$Detail/Margin/List/Priority/Dots.changed.connect(func(i: int): set_dots(i + 1))
	$Detail/Margin/List/Actions/Button.pressed.connect(_on_action)
	$Detail/Margin/List/Priority/Keys/Down.mouse_filter = Control.MOUSE_FILTER_STOP
	$Detail/Margin/List/Priority/Keys/Up.mouse_filter = Control.MOUSE_FILTER_STOP
	$Detail/Margin/List/Priority/Keys/Down.gui_input.connect(_keycap_click.bind(-1))
	$Detail/Margin/List/Priority/Keys/Up.gui_input.connect(_keycap_click.bind(1))
	($Telemetry/Margin/Rows/Drones/Key as Label).text = Words.PLAN["drones"]
	($Telemetry/Margin/Rows/Plan/Key as Label).text = Words.PLAN["plan"]
	($Telemetry/Margin/Rows/Time/Key as Label).text = Words.PLAN["time"]
	($Log/Margin/List/Title as Label).text = Words.PLAN["log"]
	$Overlay.draw.connect(_draw_overlay)
	_sync_controls()


func _leave() -> void:
	if hud != null:
		hud.set_plan_open(false)


func _on_tool_row(on: bool, k: String) -> void:
	if on != (tool == k):
		arm(k)
	else:
		_sync_controls()


func _on_filter_row(on: bool, k: String) -> void:
	if on:
		set_filter(k)
	else:
		_sync_controls()


static func _row_name(k: String) -> String:
	return {"rack": "Rack", "bench": "Bench", "all": "All", "plans": "Plans"}.get(k, k.capitalize())


func setup(p_hud, p_session, p_view) -> void:
	if view != p_view:
		if view is Control:
			view.mouse_exited.disconnect(_on_world_exit)
		if p_view is Control:
			p_view.mouse_exited.connect(_on_world_exit)
		_pointer_outside_world = false
	hud = p_hud
	session = p_session
	view = p_view


# --- opening, leaving, tabs ----------------------------------------------------------------

## Open on `p_tab` ("build", "beacons", "orders"; "" keeps the last): the render core's plan
## mode on, in the treatment set here.
func open(p_tab := "") -> void:
	if not is_open:
		is_open = true
		visible = true
		if view != null and view.has_method("set_plan_mode"):
			view.set_plan_treatment(treatment)
			view.set_plan_mode(true)
		_since = READ_S
		_log_count = -1
	set_tab(tab if p_tab == "" else p_tab)


## Leave: the normal picture back, the highlight cleared, every tool let go.
func close() -> void:
	if not is_open:
		return
	is_open = false
	visible = false
	tool = ""
	drag_from = null
	picked_beacon = -1
	picked_order = {}
	_invalidate_preview()
	_set_highlight([])
	if view != null and view.has_method("set_plan_mode"):
		view.set_plan_mode(false)
	_sync_controls()


func set_tab(p_tab: String) -> void:
	if p_tab != tab:
		tool = ""
		drag_from = null
		picked_beacon = -1
		picked_order = {}
		_invalidate_preview()
		_set_highlight([])
	tab = p_tab
	_rows_key = ""
	_sync_controls()


## Esc inside: let the tool go, else drop the pick; false when nothing was open (the HUD then
## leaves the view).
func escape() -> bool:
	if drag_from != null:
		drag_from = null
		_preview()
		return true
	if tool != "":
		arm("")
		return true
	if picked_beacon >= 0 or not picked_order.is_empty():
		picked_beacon = -1
		picked_order = {}
		_set_highlight([])
		_sync_controls()
		return true
	return false


## Arm tool `k` ("" lets go; the armed one again lets it go).
func arm(k: String) -> void:
	if k != "" and rows.has(k) and bool(rows[k].get("locked")):
		return
	tool = "" if k == tool else k
	drag_from = null
	picked_beacon = -1
	picked_order = {}
	_invalidate_preview()
	_set_highlight([])
	if tool != "":
		dots = int(_knobs().get("normal", 3))
	_sync_controls()
	_preview()


func set_filter(k: String) -> void:
	filter = k
	picked_order = {}
	_set_highlight([])
	_rows_key = ""
	_sync_controls()


# --- input (from the HUD, which has it from the WorldView first) ---------------------------

func tool_key(event: InputEventKey) -> bool:
	if not is_open:
		return false
	var keys: Dictionary = Bindings.PLAN_KEYS.get(tab, {})
	for k in keys:
		if event.physical_keycode == keys[k]:
			arm(k)
			return true
	if Bindings.is_key("dots_up", event) or Bindings.is_key("dots_down", event):
		if _dots_shown():
			set_dots(dots + (1 if Bindings.is_key("dots_up", event) else -1))
			return true
	return false


func tool_input(event: InputEvent) -> bool:
	if not is_open:
		return false
	if event is InputEventMouse:
		_pointer_outside_world = false
	if event is InputEventMouseMotion:
		pointer = hud._to_local(event.position) if hud != null else event.position
		if tool != "":
			_preview()
		return drag_from != null
	if not (event is InputEventMouseButton):
		return false
	var at: Vector2 = hud._to_local(event.position) if hud != null else event.position
	pointer = at
	if event.button_index == MOUSE_BUTTON_RIGHT:
		if event.pressed:
			_pressed_at = at
		elif tool != "" and at.distance_to(_pressed_at) <= Bindings.CLICK_SLOP_PX:
			arm("")
		return false
	if event.button_index != MOUSE_BUTTON_LEFT:
		return false
	if tool == "":
		if event.pressed and tab == "beacons":
			var id := _beacon_near(at)
			if id >= 0:
				pick_beacon(id)
				return true
		return false
	var pick := _pick()
	if PIECES.has(tool) and tool != "door":
		if event.pressed:
			if pick.is_empty():
				return true
			drag_from = pick["cell"]
			drag_face = pick["face"]
			_preview()
		elif drag_from != null:
			var to: Array = pick["cell"] if not pick.is_empty() else drag_from
			_place_piece(drag_from, to, drag_face)
			drag_from = null
		return true
	if event.pressed:
		if pick.is_empty():
			return true
		place_at(pick["cell"], pick["face"])
	return true


## The cell and face under the pointer ({} off the ground): {"cell": [x,y,z], "face": [n]}.
func _pick() -> Dictionary:
	if view == null or _pointer_outside_world:
		return {}
	var p: Dictionary = view.free_pick()
	if p.get("cell") == null:
		return {}
	var c: Vector3i = p["cell"]
	return {"cell": [c.x, c.y, c.z], "face": Dev.face_normal(int(p.get("face", 1)))}


# --- placing -------------------------------------------------------------------------------

## Place the armed building or beacon at `cell` (picked on `face`), or a door there.
func place_at(cell: Array, face: Array) -> void:
	if KIND.has(tool):
		var payload := Dev.blueprint_payload(KIND[tool], cell, face)
		if tool == "shelter":
			payload["colony"]["wall"] = materials["shelter"]
		_send(payload, _placed_blueprint.bind(dots), _refused.bind(Words.PLAN_TOOLS[tool]))
	elif tool == "pile":
		_send({"colony": {"op": "pile", "at": cell}}, Callable(), _refused.bind(Words.PLAN_TOOLS["pile"]))
	elif tool == "door":
		_place_piece(cell, cell, face)
	elif BEACON_JOBS.has(tool):
		_send({"colony": beacon_terms(tool, cell)}, Callable(), _refused.bind(Words.PLAN["beacon"].format({"kind": Words.PLAN_TOOLS[tool]})))


## The `beacon` edit for job `job` at `cell` with the settings frame's terms.
func beacon_terms(job: String, cell: Array) -> Dictionary:
	var t := {"op": "beacon", "kind": job, "at": cell, "radius": float(radius_stops[radius_index]),
		"crew": int(crew_stops[crew_index]), "priority": dots}
	var u = _until(job, until_index)
	if u != null:
		t["until"] = u
	return t


## Until option `i` for `job` as the sim takes it (null: no end).
func _until(job: String, i: int):
	var names: Array = Words.UNTIL.get(job, ["wood", "felled"])
	match i:
		1:
			return {"stored": {"item": names[0], "items": float(until_stored)}}
		2:
			return {"done": until_done}
	return null


func _until_words(job: String, condition) -> String:
	if condition == null:
		return Words.UNTIL["none"]
	if condition.has("stored"):
		var stored: Dictionary = condition["stored"]
		return Words.UNTIL["stored"].format({"n": _amount_text(float(stored["items"])), "item": stored["item"]})
	var names: Array = Words.UNTIL.get(job, ["wood", "felled"])
	return Words.UNTIL["done"].format({"n": int(condition["done"]), "verb": names[1]})


## A plan piece from cell `a` to cell `b`, pressed on `face`, as the `plan` edit.
func _place_piece(a: Array, b: Array, face: Array) -> void:
	var p := piece_payload(tool, a, b, face)
	if p.is_empty():
		return
	_send(p, Callable(), _refused.bind(Words.PLAN_TOOLS[tool]))


## The `plan` edit for plan piece `kind` dragged from cell `a` to `b` on `face`: wall, floor
## and fill on the cells beside the picked faces, dig and door on the picked cells. {} for none.
func piece_payload(kind: String, a: Array, b: Array, face: Array) -> Dictionary:
	var box := piece_box(kind, a, b, face)
	if box.is_empty():
		return {}
	var target := "air" if kind in ["dig", "door"] else str(materials.get(kind, "soil"))
	return {"colony": {"op": "plan", "box": box, "target": target, "priority": dots}}


## The box (`BoxSel`: x [start, len], y [min, max], z [start, len]) plan piece `kind` covers.
func piece_box(kind: String, a: Array, b: Array, face: Array) -> Dictionary:
	var width: int = hud.ring_width if hud != null else 512
	var depth: int = hud.world_depth if hud != null else 512
	var wrap_z: bool = hud.wrap_z if hud != null else false
	var out_a := a
	var out_b := b
	if kind in ["wall", "floor", "fill"]:
		out_a = [a[0] + face[0], a[1] + face[1], a[2] + face[2]]
		out_b = [b[0] + face[0], b[1] + face[1], b[2] + face[2]]
	var y0 := mini(out_a[1], out_b[1])
	var y1 := maxi(out_a[1], out_b[1])
	match kind:
		"floor":
			y1 = out_a[1]
			y0 = out_a[1]
		"wall":
			# One cell thick along the longer horizontal run, wall_rows tall from the press.
			var dx := absi(int(out_b[0]) - int(out_a[0]))
			var dz := absi(int(out_b[2]) - int(out_a[2]))
			if dx >= dz:
				out_b = [out_b[0], out_b[1], out_a[2]]
			else:
				out_b = [out_a[0], out_b[1], out_b[2]]
			y0 = out_a[1]
			y1 = out_a[1] + wall_rows - 1
		"door":
			# door_width across the wall (along the face's side), door_rows up from the cell.
			var along := [1, 0, 0] if absi(int(face[2])) > 0 else [0, 0, 1]
			out_b = [a[0] + along[0] * (door_width - 1), a[1], a[2] + along[2] * (door_width - 1)]
			y0 = a[1]
			y1 = a[1] + door_rows - 1
	var z: Array = Dev._interval(int(out_a[2]), int(out_b[2]), depth) if wrap_z else [mini(out_a[2], out_b[2]), absi(int(out_a[2]) - int(out_b[2])) + 1]
	return {"x": Dev._interval(int(out_a[0]), int(out_b[0]), width), "y": [maxi(y0, 0), y1], "z": z}


## Every cell of `box` (x wrapped, z on a torus), at most `max_cells`.
func box_cells(box: Dictionary, max_cells: int) -> Array[Vector3i]:
	var width: int = hud.ring_width if hud != null else 512
	var depth: int = hud.world_depth if hud != null else 512
	var out: Array[Vector3i] = []
	for dy in range(box["y"][0], box["y"][1] + 1):
		for dz in int(box["z"][1]):
			for dx in int(box["x"][1]):
				if out.size() >= max_cells:
					return out
				out.append(Vector3i(posmod(int(box["x"][0]) + dx, width), dy, posmod(int(box["z"][0]) + dz, depth)))
	return out


## A blueprint placed with other dots than normal: its Build orders get them once listed.
func _placed_blueprint(r, want: int) -> void:
	if r is Dictionary and want != int(_knobs().get("normal", 3)) and r.get("id") != null:
		_blueprint_dots[int(r["id"])] = want
		_since = READ_S


## The red tag at the pointer with the sim's words for a refused placement.
func _refused(r, what: String) -> void:
	if not (r is Dictionary):
		return
	show_refusal(Words.PLAN["blocked_line"].format({"what": what, "why": str(r.get("error", "?")).trim_suffix(".")}))


func show_refusal(text: String) -> void:
	var tag = $Refusal
	tag.set_tag("bad", Words.PLAN["blocked"], text, 0)
	tag.reset_size()
	var tag_size: Vector2 = tag.get_combined_minimum_size()
	tag.position = _clamp(pointer + Vector2(24, -tag_size.y - 12), tag_size)
	tag.visible = true
	_refusal_left = HINT_S


func _send(payload: Dictionary, on_ok := Callable(), on_refused := Callable()) -> void:
	if hud != null:
		hud._send(payload, on_ok, on_refused, true)


# --- the preview ---------------------------------------------------------------------------

func _invalidate_preview() -> void:
	# Keep the ticket so its reply can be drained before asking for another.
	_preview_asked = {}
	_preview_want = {}
	pointer_pick = {}
	preview_error = ""


func _on_world_exit() -> void:
	_pointer_outside_world = true
	pointer = Vector2(-1, -1)
	_preview()


## The armed tool's preview at the pointer: a blueprint's cells (asked of the sim, one read at
## a time), a plan piece's box, a pile's or beacon's cell; highlighted white.
func _preview() -> void:
	if tool == "" or not is_open:
		return
	var pick := _pick()
	pointer_pick = pick
	if pick.is_empty():
		var had_preview := not highlight.is_empty() or preview_error != ""
		_invalidate_preview()
		if drag_from == null:
			_set_highlight([])
			if had_preview:
				_sync_head()
		return
	if PIECES.has(tool):
		var a: Array = drag_from if drag_from != null else pick["cell"]
		var face: Array = drag_face if drag_from != null else pick["face"]
		var box := piece_box(tool, a, pick["cell"], face)
		_set_highlight(box_cells(box, preview_max))
		preview_error = ""
		_sync_head()
		return
	if KIND.has(tool):
		var want := {"kind": KIND[tool], "at": pick["cell"], "face": pick["face"]}
		if tool == "shelter":
			want["wall"] = materials["shelter"]
		_preview_want = want
		_ask_preview()
		return
	var c: Array = pick["cell"]
	var one: Array[Vector3i] = [Vector3i(c[0], c[1], c[2])]
	_set_highlight(one)


func _ask_preview() -> void:
	if _preview_ticket >= 0 or session == null or _preview_want.is_empty() or _preview_want == _preview_asked:
		return
	_preview_asked = _preview_want
	_preview_ticket = session.query_send("blueprint_preview", _preview_want)


func _take_preview() -> void:
	if _preview_ticket < 0:
		return
	var t: Dictionary = _take(_preview_ticket)
	if t["state"] == "pending":
		return
	_preview_ticket = -1
	if not _preview_want.is_empty() and _preview_want == _preview_asked \
			and t["state"] == "ready" and t["reply"] is Dictionary:
		var r: Dictionary = t["reply"]
		preview_error = "" if r.get("error") == null else str(r["error"])
		var cells: Array[Vector3i] = []
		for c in r.get("cells", []):
			if cells.size() >= preview_max:
				break
			cells.append(Vector3i(int(c[0]), int(c[1]), int(c[2])))
		_set_highlight(cells)
		_sync_head()
	# A newer preview may be wanted now that the ticket has been drained.
	_ask_preview()


func _set_highlight(cells: Array) -> void:
	var typed: Array[Vector3i] = []
	typed.assign(cells)
	if typed == highlight:
		return
	highlight = typed
	if view != null and view.has_method("set_plan_highlight"):
		view.set_plan_highlight(typed)


# --- beacons and orders --------------------------------------------------------------------

## Pick beacon `id` (−1 none) to edit: the settings frame shows its terms; its cells go white.
func pick_beacon(id: int) -> void:
	tool = ""
	_invalidate_preview()
	picked_beacon = id
	picked_order = {}
	var b := _beacon(id)
	_picked_terms = {"radius": float(b.get("radius", 12.0)),
		"crew": int(b.get("crew", 3)), "until": b.get("until")}
	if not b.is_empty():
		dots = int(b.get("priority", 3))
		_ask_cells(id)
	_sync_controls()


## Pick order entry `e` (from `orders()`; {} none): its cells go white.
func pick_order(e: Dictionary) -> void:
	picked_order = e
	picked_beacon = -1
	tool = ""
	_invalidate_preview()
	if not e.is_empty():
		dots = int(e.get("priority", 3))
		_ask_cells(int(e["id"]))
	else:
		_set_highlight([])
	_rows_key = ""
	_sync_controls()


func _ask_cells(id: int) -> void:
	if session == null:
		return
	_cells_for = id
	_cells_ticket = session.query_send("order_cells", {"id": id})


func _take_cells() -> void:
	if _cells_ticket < 0:
		return
	var t: Dictionary = _take(_cells_ticket)
	if t["state"] == "pending":
		return
	_cells_ticket = -1
	if t["state"] != "ready" or not (t["reply"] is Dictionary):
		return
	var r: Dictionary = t["reply"]
	var picked_id := picked_beacon if picked_beacon >= 0 else int(picked_order.get("id", -1))
	if int(r.get("id", -2)) != picked_id:
		return
	picked_cells = r.get("cells", [])
	var cells: Array[Vector3i] = []
	for c in picked_cells:
		cells.append(Vector3i(int(c[0]), int(c[1]), int(c[2])))
	_set_highlight(cells)


## Set the dots: the armed tool's next placement, the picked beacon's or order's (an edit).
func set_dots(n: int) -> void:
	var levels := int(_knobs().get("levels", 5))
	n = clampi(n, 1, levels)
	dots = n
	if picked_beacon >= 0:
		_send({"colony": {"op": "beacon_set", "id": picked_beacon, "priority": n}})
	elif not picked_order.is_empty():
		_order_priority(picked_order, n)
		picked_order["priority"] = n
	_sync_controls()


func _order_priority(e: Dictionary, n: int) -> void:
	match str(e.get("what", "")):
		"blueprint":
			for o in e.get("orders", []):
				_send(Dev.priority_payload(int(o), n))
		"piece":
			if not picked_cells.is_empty():
				_send({"colony": {"op": "plan_priority", "cells": picked_cells, "dots": n}})
		"beacon":
			_send({"colony": {"op": "beacon_set", "id": int(e["id"]), "priority": n}})
		_:
			_send(Dev.priority_payload(int(e["id"]), n))


## The detail frame's button: Remove the picked beacon, or Cancel the picked order.
func _on_action() -> void:
	if picked_beacon >= 0:
		_send(Dev.cancel_payload(picked_beacon))
		picked_beacon = -1
	elif not picked_order.is_empty():
		var e := picked_order
		if str(e.get("what", "")) == "piece":
			if not picked_cells.is_empty():
				_send({"colony": {"op": "plan_clear", "cells": picked_cells}})
		else:
			if hud != null:
				hud.cancelled[int(e["id"])] = true
			_send(Dev.cancel_payload(int(e["id"])))
		picked_order = {}
	_set_highlight([])
	_rows_key = ""
	_sync_controls()


func _on_material(i: int) -> void:
	var opts: Array = TOOL_MATERIALS.get(tool, [])
	if i >= 0 and i < opts.size():
		materials[tool] = opts[i]
		_preview()


func _on_beacon_term(which: String, i: int) -> void:
	if picked_beacon >= 0:
		var value = _beacon_choices[which][i]
		_picked_terms[which] = value
		var terms := {"op": "beacon_set", "id": picked_beacon}
		terms[which] = "never" if value == null else value
		_send({"colony": terms})
		_sync_controls()
		return
	match which:
		"radius":
			radius_index = i
		"crew":
			crew_index = i
		"until":
			until_index = i


func _keycap_click(event: InputEvent, by: int) -> void:
	if event is InputEventMouseButton and event.pressed and event.button_index == MOUSE_BUTTON_LEFT:
		set_dots(dots + by)


## Every open order and plan as the Orders tab lists them, highest dots first: unbuilt
## blueprints (their Build orders together), plan pieces with work left, beacons, and the other
## orders not opened by a blueprint, beacon or plan. Each {what, id, name, state, priority, ...}.
func orders() -> Array:
	var reply: Dictionary = hud.reply if hud != null else {}
	var designations := {}
	for d in reply.get("designations", []):
		designations[int(d.get("id", -1))] = d
	var out: Array = []
	for b in buildings:
		var orders_of: Array = b.get("orders", [])
		var state := "open"
		var pri := 0
		for o in orders_of:
			var d: Dictionary = designations.get(int(o), {})
			pri = maxi(pri, int(d.get("priority", 0)))
			var s := _order_state(d)
			if s in ["impossible", "refused"] or (s == "taken" and state == "open"):
				state = s if s != "taken" else "working"
		out.append({"what": "blueprint", "id": int(b["id"]), "name": Words.BUILDINGS.get(str(b.get("kind", "")), str(b.get("kind", ""))),
			"state": state, "priority": pri if pri > 0 else int(_knobs().get("normal", 3)), "orders": orders_of,
			"at": b.get("at"), "built": int(b.get("built", 0)), "cells": int(b.get("cells", 0))})
	for p in reply.get("plan", []):
		if int(p.get("done", 0)) >= int(p.get("cells", 0)):
			continue
		var info: Dictionary = pieces.get(int(p["id"]), {})
		var blocked: Dictionary = p.get("blocked", {})
		var state := "impossible" if not blocked.is_empty() else ("working" if int(p.get("working", 0)) > 0 else "open")
		out.append({"what": "piece", "id": int(p["id"]), "name": Words.PLAN["piece_dig"] if info.get("dig", false) else Words.PLAN["piece_fill"],
			"state": state, "priority": int(info.get("priority", _knobs().get("normal", 3))), "row": p, "info": info})
	for b in reply.get("beacons", []):
		if str(b.get("state", "")) == "done":
			continue
		out.append({"what": "beacon", "id": int(b["id"]), "name": Words.PLAN["beacon"].format({"kind": Words.PLAN_TOOLS.get(str(b.get("kind", "")), str(b.get("kind", "")))}),
			"state": _beacon_state(b), "priority": int(b.get("priority", 3)), "row": b})
	for d in reply.get("designations", []):
		var kind := str(d.get("kind", ""))
		if kind in ["build", "haul"] or d.get("beacon") != null or d.get("plan") != null or str(d.get("status", "")) == "done":
			continue
		out.append({"what": "order", "id": int(d["id"]), "name": Words.verb(kind).capitalize(), "state": _order_state(d),
			"priority": int(d.get("priority", 3)), "row": d})
	out.sort_custom(func(a, b): return a["priority"] > b["priority"] or (a["priority"] == b["priority"] and a["id"] < b["id"]))
	return out


## The entries the Orders tab's filter keeps.
func filtered(entries: Array) -> Array:
	return entries.filter(func(e):
		match filter:
			"plans":
				return e["what"] in ["blueprint", "piece"]
			"beacons":
				return e["what"] == "beacon"
			"stuck":
				return e["state"] in ["impossible", "refused"]
		return true)


func _order_state(d: Dictionary) -> String:
	if d.is_empty():
		return "open"
	var nd = d.get("not_delivered")
	if nd is Dictionary:
		return "drone" if str(nd.get("reason", "")) == "en_route" else "impossible"
	if d.get("blocked") != null:
		return "impossible"
	if str(d.get("status", "")) == "claimed":
		return "taken"
	if not (d.get("refused", []) as Array).is_empty():
		return "refused"
	return "open"


func _beacon_state(b: Dictionary) -> String:
	var nd = b.get("not_delivered")
	if nd is Dictionary:
		return "drone" if str(nd.get("reason", "")) == "en_route" else "impossible"
	return {"working": "working", "waiting": "waiting", "done": "done"}.get(str(b.get("state", "")), "open")


func _beacon(id: int) -> Dictionary:
	if hud == null:
		return {}
	for b in hud.reply.get("beacons", []):
		if int(b.get("id", -1)) == id:
			return b
	return {}


func _beacon_near(at: Vector2) -> int:
	var best := -1
	var best_d := beacon_pick_px
	for b in (hud.reply.get("beacons", []) if hud != null else []):
		var p: Vector2 = _beacon_screen(b)
		if p.x < 0.0:
			continue
		var d := p.distance_to(at)
		if d < best_d:
			best_d = d
			best = int(b["id"])
	return best


## A beacon's marker on screen: its cell's top centre (−1, −1 when not drawn).
func _beacon_screen(b: Dictionary) -> Vector2:
	if hud == null or not (b.get("cell") is Array):
		return Vector2(-1, -1)
	var c: Array = b["cell"]
	return hud._world_local(Vector3(c[0] + 0.5, c[1] + 1.0, c[2] + 0.5))


func _knobs() -> Dictionary:
	return hud.orders_knobs if hud != null else {"levels": 5, "normal": 3}


# --- each frame ----------------------------------------------------------------------------

func _process(delta: float) -> void:
	if not is_open:
		return
	_since += delta
	if _since >= READ_S:
		_since = 0.0
		_ask_reads()
	_take_reads()
	if KIND.has(tool):
		_preview()
	_take_preview()
	_take_cells()
	if _refusal_left > 0.0:
		_refusal_left -= delta
		$Refusal.visible = _refusal_left > 0.0
	_sync_tags()
	_sync_telemetry()
	_sync_log()
	_sync_orders()
	# Frames fit what they hold (fields come and go with the tab and the tool).
	_fit($Detail, true)
	_fit($Menu, false)
	$Overlay.queue_redraw()


func _ask_reads() -> void:
	if session == null:
		return
	if _buildings_ticket < 0:
		_buildings_ticket = session.query_send("buildings", null)
	if _plan_ticket < 0:
		_plan_ticket = session.query_send("plan", null)


func _take_reads() -> void:
	if _buildings_ticket >= 0:
		var t: Dictionary = _take(_buildings_ticket)
		if t["state"] != "pending":
			_buildings_ticket = -1
			if t["state"] == "ready" and t["reply"] is Dictionary:
				buildings = t["reply"].get("buildings", [])
				_apply_blueprint_dots()
	if _plan_ticket >= 0:
		var t: Dictionary = _take(_plan_ticket)
		if t["state"] != "pending":
			_plan_ticket = -1
			if t["state"] == "ready" and t["reply"] is Dictionary:
				pieces = plan_pieces(t["reply"])


## Each plan piece's centre (cells), whether it is all dig, its material, its dots and its
## cells, from `query("plan")`'s chunks.
static func plan_pieces(reply: Dictionary) -> Dictionary:
	var out := {}
	for ch in reply.get("chunks", []):
		for c in ch.get("cells", []):
			var id := int(c.get("piece", -1))
			var p: Dictionary = out.get(id, {"sum": Vector3.ZERO, "n": 0, "dig": true, "material": "", "priority": 0, "top": -1})
			var cell: Array = c["cell"]
			p["sum"] += Vector3(cell[0], cell[1], cell[2])
			p["n"] += 1
			p["top"] = maxi(int(p["top"]), int(cell[1]))
			var target := str(c.get("target", "air"))
			if target != "air":
				p["dig"] = false
				p["material"] = target
			p["priority"] = maxi(int(p["priority"]), int(c.get("priority", 0)))
			out[id] = p
	for id in out:
		var p: Dictionary = out[id]
		var mid: Vector3 = p["sum"] / float(maxi(int(p["n"]), 1))
		p["centre"] = Vector3(mid.x + 0.5, float(p["top"]) + 1.0, mid.z + 0.5)
	return out


## Blueprints placed with other dots: their Build orders get them once listed.
func _apply_blueprint_dots() -> void:
	for b in buildings:
		var id := int(b.get("id", -1))
		if _blueprint_dots.has(id):
			for o in b.get("orders", []):
				_send(Dev.priority_payload(int(o), int(_blueprint_dots[id])))
			_blueprint_dots.erase(id)


func _take(ticket: int) -> Dictionary:
	if hud != null:
		return hud.Brush.take(session, ticket)
	return {"state": "lost"}


# --- the frames' contents ------------------------------------------------------------------

func _sync_controls() -> void:
	if not is_node_ready():
		return
	for k in tabs:
		tabs[k].set_pressed_no_signal(k == tab)
	for k in menu_lists:
		menu_lists[k].visible = k == tab
	for k in rows:
		var row: BaseButton = rows[k]
		row.set_pressed_no_signal(k == tool or (k == "f_" + filter and tab == "orders"))
	_fit($Menu, false)
	var levels := int(_knobs().get("levels", 5))
	var d := $Detail/Margin/List/Priority/Dots as NeonPriorityDots
	d.levels = levels
	d.index = clampi(dots, 1, levels) - 1
	var mats: Array = TOOL_MATERIALS.get(tool, [])
	$Detail/Margin/List/Material.visible = tab == "build" and not mats.is_empty()
	if not mats.is_empty():
		var arrows := $Detail/Margin/List/Material/Arrows
		var names := PackedStringArray()
		for m in mats:
			names.append(Words.MATERIALS.get(m, m))
		arrows.set("options", names)
		arrows.set("index", maxi(mats.find(materials.get(tool, mats[0])), 0))
	var beacon_terms_shown := tab == "beacons" and (tool != "" or picked_beacon >= 0)
	for f in ["Radius", "Until", "Crew"]:
		get_node("Detail/Margin/List/" + f).visible = beacon_terms_shown
	if beacon_terms_shown:
		_sync_beacon_terms()
	$Detail/Margin/List/Rows.visible = tab == "orders"
	$Detail/Margin/List/Priority.visible = _dots_shown()
	var action := ""
	if picked_beacon >= 0:
		action = Words.PLAN["remove"]
	elif not picked_order.is_empty():
		action = Words.PLAN["cancel"]
	$Detail/Margin/List/Actions.visible = action != ""
	($Detail/Margin/List/Actions/Button/Content/Text as Label).text = " %s " % action
	_sync_head()
	_sync_detail_visible()


func _dots_shown() -> bool:
	return tool != "" and tool != "pile" or picked_beacon >= 0 or not picked_order.is_empty()


func _sync_beacon_terms() -> void:
	var job := tool if picked_beacon < 0 else str(_beacon(picked_beacon).get("kind", "fell"))
	var radii := Array(radius_stops).map(func(n): return float(n))
	var crews := Array(crew_stops)
	var ends := [null, _until(job, 1), _until(job, 2)]
	var indices := [radius_index, crew_index, until_index]
	if picked_beacon >= 0:
		indices[0] = _show_stop(radii, _picked_terms["radius"])
		indices[1] = _show_stop(crews, _picked_terms["crew"])
		var saved_until = _picked_terms["until"]
		indices[2] = ends.find(saved_until)
		if indices[2] < 0:
			indices[2] = ends.size()
			ends.append(saved_until)
	_beacon_choices = {"radius": radii, "crew": crews, "until": ends}
	var radius := $Detail/Margin/List/Radius/Slider as NeonDotSlider
	radius.stops = PackedStringArray(radii.map(_amount_text))
	radius.index = indices[0]
	var crew := $Detail/Margin/List/Crew/Slider as NeonDotSlider
	crew.stops = PackedStringArray(crews.map(func(n): return str(n)))
	crew.index = indices[1]
	var until := $Detail/Margin/List/Until/Arrows as NeonArrows
	until.options = PackedStringArray(ends.map(func(u): return _until_words(job, u)))
	until.index = indices[2]


static func _amount_text(n: float) -> String:
	return String.num(n).trim_suffix(".0")


static func _show_stop(stops: Array, value) -> int:
	var i := stops.find(value)
	if i < 0:
		i = stops.bsearch(value)
		stops.insert(i, value)
	return i


## The detail frame's head: the armed tool's name with its preview's state, or the picked
## beacon's or order's.
func _sync_head() -> void:
	var head := $Detail/Margin/List/Head
	var title := ""
	var text := ""
	var bad := false
	if tool != "":
		title = Words.PLAN_TOOLS.get(tool, tool)
		if BEACON_JOBS.has(tool):
			# Round 5's beacon settings start at the radius: no head for a new beacon.
			title = ""
		elif preview_error != "" and KIND.has(tool):
			text = preview_error.substr(0, 1).to_upper() + preview_error.substr(1) + ("" if preview_error.ends_with(".") else ".")
			bad = true
		elif KIND.has(tool) and not highlight.is_empty():
			text = Words.PLAN["cells"].format({"n": highlight.size()})
		elif PIECES.has(tool) and tool != "door":
			text = Words.PLAN["drag"]
		else:
			text = Words.PLAN["click"]
	elif picked_beacon >= 0:
		var b := _beacon(picked_beacon)
		title = Words.PLAN["beacon"].format({"kind": Words.PLAN_TOOLS.get(str(b.get("kind", "")), "")})
		text = beacon_line(b)
	# A picked order is its selected row (the Orders tab's list): no head over it.
	head.visible = title != ""
	($Detail/Margin/List/Head/List/Name as Label).text = title
	($Detail/Margin/List/Head/List/Line as Label).text = text
	var c := bad_color if bad else Color.WHITE
	($Detail/Margin/List/Head/List/Name as Label).add_theme_color_override("font_color", c)
	var box: StyleBox = head.get_theme_stylebox("panel")
	if box is StyleBoxFlat:
		if not head.has_meta("own_box"):
			box = box.duplicate()
			head.add_theme_stylebox_override("panel", box)
			head.set_meta("own_box", true)
		(box as StyleBoxFlat).border_color = c
		(box as StyleBoxFlat).bg_color = Color(0, 0, 0, 0)


## The detail frame shows only while it holds something.
func _sync_detail_visible() -> void:
	var list := $Detail/Margin/List
	var any := false
	for c in list.get_children():
		if c.visible:
			any = true
	$Detail.visible = any
	_fit($Detail, true)


func beacon_line(b: Dictionary) -> String:
	match _beacon_state(b):
		"drone":
			return Words.PLAN["beacon_en_route"]
		"working":
			return Words.PLAN["beacon_working"].format({"taken": (b.get("taken", []) as Array).size(), "crew": int(b.get("crew", 0)), "done": int(b.get("done", 0))})
		"waiting":
			return Words.PLAN["beacon_waiting"].format({"why": str(b.get("why", "")).replace("_", " ")})
		"done":
			return Words.PLAN["beacon_done"].format({"done": int(b.get("done", 0))})
	return Words.PLAN["state_open"].capitalize()


## The Orders tab's rows: name, state, dots; a click picks.
func _sync_orders() -> void:
	if tab != "orders":
		return
	var entries := filtered(orders())
	var key := JSON.stringify(entries.map(func(e): return [e["what"], e["id"], e["state"], e["priority"]])) + str(picked_order.get("id", -1))
	if key == _rows_key:
		return
	_rows_key = key
	var list := $Detail/Margin/List/Rows
	for c in list.get_children():
		c.queue_free()
	_order_rows = []
	var levels := int(_knobs().get("levels", 5))
	for e in entries:
		var row: BaseButton = hud.Kit.button(&"TableRow", "", true) if hud != null else BaseButton.new()
		row.custom_minimum_size = Vector2(0, 40)
		row.focus_mode = Control.FOCUS_NONE
		var content: HBoxContainer = row.get_node("Content")
		content.add_theme_constant_override("separation", 10)
		var n := hud.Kit.label(str(e["name"]), &"SmallText") as Label
		n.custom_minimum_size = Vector2(130, 0)
		n.clip_text = true
		content.add_child(n)
		var s := hud.Kit.label(Words.PLAN["state_" + str(e["state"])], &"SmallTextLabel") as Label
		s.size_flags_horizontal = Control.SIZE_EXPAND_FILL
		if e["state"] in ["impossible", "refused"]:
			s.add_theme_color_override("font_color", bad_color)
		content.add_child(s)
		var d := NeonPriorityDots.new()
		d.levels = levels
		d.index = clampi(int(e["priority"]), 1, levels) - 1
		d.lit_color = pending_color
		d.mouse_filter = Control.MOUSE_FILTER_IGNORE
		d.size_flags_vertical = Control.SIZE_SHRINK_CENTER
		content.add_child(d)
		row.set_pressed_no_signal(int(picked_order.get("id", -1)) == int(e["id"]))
		row.pressed.connect(func(): pick_order({} if int(picked_order.get("id", -1)) == int(e["id"]) else e))
		list.add_child(row)
		_order_rows.append(row)
	_sync_detail_visible()


func _sync_telemetry() -> void:
	var reply: Dictionary = hud.reply if hud != null else {}
	var out := 0
	for d in reply.get("designations", []) + reply.get("beacons", []):
		var nd = d.get("not_delivered")
		if nd is Dictionary and str(nd.get("reason", "")) == "en_route":
			out += 1
	($Telemetry/Margin/Rows/Drones/Value as Label).text = Words.PLAN["drones_out"].format({"n": out})
	var pending := buildings.size()
	for p in reply.get("plan", []):
		if int(p.get("done", 0)) < int(p.get("cells", 0)):
			pending += 1
	($Telemetry/Margin/Rows/Plan/Value as Label).text = Words.PLAN["plan_pending_one"] if pending == 1 else Words.PLAN["plan_pending"].format({"n": pending})
	var time_row := $Telemetry/Margin/Rows/Time
	var clock_text: String = hud._clock_text if hud != null else ""
	time_row.visible = clock_text != ""
	if clock_text != "" and hud != null:
		var row: Node = hud.clock.get_node("Margin/Row")
		var v: String = Words.PLAN["time_value"].format({"day": (row.get_node("Day") as Label).text.trim_prefix("Day ").strip_edges(), "time": clock_text, "speed": (row.get_node("Speed") as Label).text})
		if row.get_node("Paused").visible:
			v += " · " + Words.PLAN["paused"]
		(time_row.get_node("Value") as Label).text = v


func _sync_log() -> void:
	if hud == null or hud.entries.size() == _log_count:
		return
	_log_count = hud.entries.size()
	var lines := $Log/Margin/List/Lines
	for c in lines.get_children():
		c.queue_free()
	var last: Array = hud.entries.slice(maxi(hud.entries.size() - LOG_LINES, 0))
	for e in last:
		var l := hud.Kit.label(Words.line(e), &"SmallText") as Label
		l.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
		l.custom_minimum_size = Vector2(564, 38)
		l.vertical_alignment = VERTICAL_ALIGNMENT_TOP
		lines.add_child(l)
	$Log.visible = not last.is_empty()
	$Log.reset_size()
	$Log.offset_top = -24.0 - $Log.get_combined_minimum_size().y


# --- tags pinned in the world, and the overlay ---------------------------------------------

## One tag per unbuilt blueprint, plan piece with work left, beacon, and refused or impossible
## order, at its place; amber pending, cyan a working beacon, red blocked, white the picked.
func _sync_tags() -> void:
	var want := {}
	var levels := int(_knobs().get("levels", 5))
	var picked_id := picked_beacon if picked_beacon >= 0 else int(picked_order.get("id", -1))
	for e in orders():
		var at := Vector2(-1, -1)
		var state := "pend"
		var title := str(e["name"])
		var line := ""
		match str(e["what"]):
			"blueprint":
				if e.get("at") is Array:
					at = hud._metres_local(e["at"])
				line = Words.PLAN["planned"] if int(e["built"]) == 0 else Words.PLAN["building"].format({"built": e["built"], "cells": e["cells"]})
			"piece":
				var info: Dictionary = e.get("info", {})
				if info.has("centre"):
					at = hud._world_local(info["centre"])
				var row: Dictionary = e["row"]
				var mat: String = "" if info.get("dig", true) else Words.MATERIALS.get(str(info.get("material", "")), "") + " · "
				line = Words.PLAN["piece_line"].format({"material": mat, "cells": int(row.get("cells", 0)), "done": int(row.get("done", 0))})
				var blocked: Dictionary = row.get("blocked", {})
				if not blocked.is_empty():
					state = "bad"
					line = Words.PLAN["blocked_line"].format({"what": title, "why": Words.reason("impossible", str(blocked.keys()[0]))})
					title = Words.PLAN["blocked"]
			"beacon":
				var b: Dictionary = e["row"]
				at = _beacon_screen(b) + Vector2(0, -96)
				state = "ok" if e["state"] == "working" else "pend"
				line = beacon_line(b)
			"order":
				var d: Dictionary = e["row"]
				if not (e["state"] in ["impossible", "refused"]) or not (d.get("at") is Array):
					continue
				at = hud._metres_local(d["at"])
				state = "bad"
				if e["state"] == "refused":
					var r: Dictionary = d["refused"][0]
					title = Words.PLAN["refused"]
					line = Words.PLAN["refused_line"].format({"who": Words.who(int(r.get("by", -1))), "why": Words.reason("refused", str(r.get("why", "")))})
				else:
					title = Words.PLAN["impossible"]
					var why := str(d.get("blocked", "")) if d.get("blocked") != null else str((d.get("not_delivered", {}) as Dictionary).get("reason", ""))
					line = Words.PLAN["blocked_line"].format({"what": str(e["name"]), "why": Words.reason("impossible" if d.get("blocked") != null else "not_delivered", why)})
		if e["state"] == "impossible" and state == "pend":
			state = "bad"
		if int(e["id"]) == picked_id:
			state = "hi"
		if at.x < 0.0:
			continue
		var k := "%s%d" % [e["what"], e["id"]]
		want[k] = [state, title, line, int(e["priority"]), at]
	# The beacon about to be placed: its terms on a pending tag at its ring's lower left.
	if BEACON_JOBS.has(tool) and not pointer_pick.is_empty():
		var c: Array = pointer_pick["cell"]
		var r := float(radius_stops[radius_index])
		var at: Vector2 = hud._world_local(Vector3(c[0] + 0.5 - r, c[1] + 1.0, c[2] + 0.5 + r))
		if at.x >= 0.0:
			var u = _until(tool, until_index)
			var names: Array = Words.UNTIL.get(tool, ["wood", "felled"])
			var until_words := ""
			if u != null:
				until_words = Words.PLAN["until_tag"].format({"until": "%d %s" % [until_stored, names[0]] if until_index == 1 else "%d %s" % [until_done, names[1]]})
			want["new_beacon"] = ["pend", Words.PLAN["beacon"].format({"kind": Words.PLAN_TOOLS[tool]}),
				Words.PLAN["tag_beacon"].format({"radius": int(r), "crew": int(crew_stops[crew_index]), "until": until_words}), dots,
				at - TAG_LIFT + Vector2(0, 12 + 60)]
	for k in _tags.keys():
		if not want.has(k):
			_tags[k].queue_free()
			_tags.erase(k)
	for k in want:
		var tag = _tags.get(k)
		if tag == null:
			tag = TagScene.instantiate()
			tag.name = "Tag_" + k
			$Tags.add_child(tag)
			_tags[k] = tag
		var w: Array = want[k]
		tag.set_tag(w[0], w[1], w[2], w[3], levels)
		var tag_size: Vector2 = tag.get_combined_minimum_size()
		tag.position = (w[4] + TAG_LIFT - Vector2(0, tag_size.y)).round()


func _draw_overlay() -> void:
	if hud == null:
		return
	var o: Control = $Overlay
	# Beacons: their reach as a dashed ring on the ground and a marker over their cell; cyan
	# working, amber pending, white the picked one.
	if tab == "beacons" or picked_beacon >= 0:
		for b in hud.reply.get("beacons", []):
			var c: Array = b.get("cell", [])
			if c.size() < 3:
				continue
			var col := live_color if _beacon_state(b) == "working" else pending_color
			if int(b["id"]) == picked_beacon:
				col = Color.WHITE
			_ring(o, Vector3(c[0] + 0.5, c[1] + 1.0, c[2] + 0.5), float(b.get("radius", 0.0)), col, 2.0, 6.0)
			_marker(o, _beacon_screen(b), col)
	if BEACON_JOBS.has(tool) and not pointer_pick.is_empty():
		var c: Array = pointer_pick["cell"]
		var centre := Vector3(c[0] + 0.5, c[1] + 1.0, c[2] + 0.5)
		var fill := pending_color
		fill.a = 0.07
		_ring(o, centre, float(radius_stops[radius_index]), pending_color, 3.0, 12.0, fill)
		_marker(o, hud._world_local(centre), pending_color)


## A dashed circle of `radius` cells round `centre` (voxels), projected; `fill` its inside.
func _ring(o: Control, centre: Vector3, radius: float, col: Color, width: float, dash: float, fill := Color(0, 0, 0, 0)) -> void:
	var pts := PackedVector2Array()
	for i in 49:
		var a := TAU * i / 48.0
		var p: Vector2 = hud._world_local(centre + Vector3(cos(a), 0, sin(a)) * radius)
		if p.x < 0.0:
			return
		pts.append(p)
	if fill.a > 0.0:
		var poly := pts.slice(0, pts.size() - 1)
		if Geometry2D.triangulate_polygon(poly).size() > 0:
			o.draw_colored_polygon(poly, fill)
	for i in pts.size() - 1:
		var a := pts[i]
		var b := pts[i + 1]
		var n := maxi(int(a.distance_to(b) / dash), 1)
		for j in n:
			if j % 2 == 0:
				o.draw_line(a.lerp(b, float(j) / n), a.lerp(b, float(j + 1) / n), col, width)


func _marker(o: Control, p: Vector2, col: Color) -> void:
	if p.x < 0.0:
		return
	o.draw_rect(Rect2(p + Vector2(-1.5, -96), Vector2(3, 96)), col)
	o.draw_rect(Rect2(p + Vector2(-9, -114), Vector2(18, 18)), col)


## Size `frame` to what it holds, keeping its right edge (`right`: anchored to the screen's
## right) or its left, and its top.
static func _fit(frame: Control, right: bool) -> void:
	var m := frame.get_combined_minimum_size()
	if right:
		frame.offset_left = frame.offset_right - m.x
	else:
		frame.offset_right = frame.offset_left + m.x
	frame.offset_bottom = frame.offset_top + m.y


func _clamp(at: Vector2, box_size: Vector2) -> Vector2:
	return Vector2(clampf(at.x, 8.0, maxf(8.0, size.x - box_size.x - 8.0)), clampf(at.y, 8.0, maxf(8.0, size.y - box_size.y - 8.0)))


## Where the animal panel goes under the plan view's tool list (HUD pixels).
func menu_bottom() -> float:
	return $Menu.position.y + $Menu.size.y
