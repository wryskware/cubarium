class_name ColonyWindow
extends Control
## **The colony window** (COLONY-WINDOW; Wrysk 2026-12-08): one bracket frame in the centre of
## the screen with two tabs. **Crafting**: a row per crafting building down the left, the picked
## one's panel on the right (round 7's option C, design/ui/round7-crafting/): its recipes, the
## order ("Make N" and "Keep N in the store", both) and the queue (made, who is making one and how
## far along, why it waits, Cancel). **Inventory**: an Overview row (everything the colony holds,
## summed over every store and what lies loose) and a row per store, the picked row's contents on
## the right. The list scrolls, so a colony of many stores still fits.
##
## The colony HUD (colony_hud.gd) owns it: the tools' Crafting row and key 3 open and close it,
## Esc and Close close it, and a world click that picked no animal asks `building_at` here and
## opens it on the crafting building's (or the store's) panel. It reads the HUD's last colony
## reply (`crafting`, `stores`, `loose`) and sends its edits through the HUD (`craft`,
## `craft_keep`, `craft_cancel`): /build/scratch/COLONY-WINDOW/interface.md. Nothing waits on the
## sim. Words are colony_words.gd's `WINDOW`.

const Words := preload("res://ui/colony/colony_words.gd")
const Kit := preload("res://ui/colony/colony_kit.gd")
const Brush := preload("res://ui/colony/colony_brush.gd")
const Dashes := preload("res://ui/neon/style_box_neon_dashes.gd")

## The order steppers' range.
const COUNT_MIN := 1
const COUNT_MAX := 99
## How long a Keep click shows as asked before the colony's reply has to agree (s).
const ASKED_S := 3.0
## The glyph of a crafting building's row by its kind (round 7's placeholders).
const KIND_GLYPH := {"grill": "grill", "workbench": "bench"}
const RECIPE_GLYPH := {"meal": "meal", "spear": "spear"}
## The item a waiting reason says is missing (its chip shows the dash).
const WAIT_ITEM := {"no_meat": "meat", "no_wood": "wood", "no_water": "water", "no_stone": "stone"}
const INK := Color("#F7F0FF")
const LABELS := Color("#A595D8")
const WARM := Color("#FDA243")
const ACCENT := Color("#42C5F8")

var hud = null
## "crafting" or "inventory".
var tab := "crafting"
## The picked crafting building's id (−1: the first).
var picked_building := -1
## The picked store's id (`StoreRow.id`; −1: the Overview).
var picked_store := -1
## The steppers' counts and the picked recipe, by building id.
var make_counts := {}
var keep_counts := {}
var recipes := {}

var frame: Control
var tab_buttons := {}
var note: Label
var close_button: BaseButton
var list_scroll: ScrollContainer
var rows: VBoxContainer
var side: ScrollContainer
var panel: VBoxContainer

## Keep clicks not yet seen in a colony reply: building id -> {"on", "count", "at"}.
var _asked := {}
var _building_ticket := -1
## What the list and the panel were last built from (each is rebuilt only when it changes).
var _list_sig := ""
var _panel_sig := ""


func _ready() -> void:
	frame = $Frame
	tab_buttons = {"crafting": $Frame/Margin/Box/Head/Tabs/Crafting, "inventory": $Frame/Margin/Box/Head/Tabs/Inventory}
	for t in tab_buttons:
		(tab_buttons[t].get_node("Label") as Label).text = Words.WINDOW["tab_" + t]
		tab_buttons[t].pressed.connect(pick_tab.bind(t))
	note = $Frame/Margin/Box/Head/Note
	close_button = $Frame/Margin/Box/Head/Close
	Kit.button_text(close_button).text = Words.WINDOW["close"]
	close_button.pressed.connect(func():
		if hud != null:
			hud.set_window_open(false)
		else:
			close())
	list_scroll = $Frame/Margin/Box/Body/List
	rows = $Frame/Margin/Box/Body/List/Rows
	side = $Frame/Margin/Box/Body/Side
	panel = $Frame/Margin/Box/Body/Side/Pad/Panel
	var sep := Dashes.new()
	sep.top = false
	sep.left = true
	($Frame/Margin/Box/Body/Sep as Panel).add_theme_stylebox_override("panel", sep)


func setup(p_hud) -> void:
	hud = p_hud


## Open on `p_tab` ("crafting", "inventory"; "" the last one shown).
func open(p_tab := "") -> void:
	if p_tab != "":
		tab = p_tab
	visible = true
	_sync(true)


func close() -> void:
	visible = false


func is_open() -> bool:
	return visible


## A new world: forget its picks, counts and questions.
func forget() -> void:
	close()
	tab = "crafting"
	picked_building = -1
	picked_store = -1
	make_counts = {}
	keep_counts = {}
	recipes = {}
	_asked = {}
	_building_ticket = -1
	_list_sig = ""
	_panel_sig = ""


## Open on crafting building `id`'s panel.
func show_building(id: int) -> void:
	picked_building = id
	_open_from_hud("crafting")


## Open on the Inventory tab with the store of building `building` picked.
func show_store(building: int) -> void:
	for s in _stores():
		if int(s.get("building", -1)) == building:
			picked_store = int(s.get("id", -1))
	_open_from_hud("inventory")


func _open_from_hud(p_tab: String) -> void:
	if hud != null:
		hud.set_window_open(true, p_tab)
	else:
		open(p_tab)


func pick_tab(t: String) -> void:
	tab = t
	_sync(true)


## Pick a row of the open tab's list: a building id (Crafting), a store id or −1 the Overview
## (Inventory).
func pick_row(key: int) -> void:
	if tab == "crafting":
		picked_building = key
	else:
		picked_store = key
	_sync(true)


# --- the world click ----------------------------------------------------------------------------

## Ask the sim which building holds world cell `cell` (a click that picked no animal); its
## reply opens the window on that building, later (`poll`).
func ask_building_at(cell: Vector3i) -> void:
	if hud == null or hud.session == null:
		return
	# A newer click wins: the older answer is never taken.
	_building_ticket = hud.session.query_send("building_at", {"cell": [cell.x, cell.y, cell.z]})
	poll()


## Once a frame (the HUD's `_process`): take the `building_at` answer if it has come, and show
## the HUD's newest colony reply.
func poll() -> void:
	if _building_ticket >= 0 and hud != null and hud.session != null:
		var t := Brush.take(hud.session, _building_ticket)
		if t["state"] != "pending":
			_building_ticket = -1
			if t["state"] == "ready":
				_on_building(t["reply"])
	if visible:
		_sync()


func _on_building(r) -> void:
	if not (r is Dictionary) or r.has("error"):
		return
	if bool(r.get("crafting", false)):
		show_building(int(r.get("id", -1)))
	elif bool(r.get("store", false)):
		show_store(int(r.get("id", -1)))


# --- orders -------------------------------------------------------------------------------------

func make_count(id: int) -> int:
	return int(make_counts.get(id, COUNT_MIN))


## The Keep stepper's count: what was asked, else the kept order's, else the stepper's own.
func keep_count(id: int) -> int:
	if _asked.has(id):
		return int(_asked[id]["count"])
	var o := _order(_row(id))
	if str(o.get("mode", "")) == "keep":
		return int(o.get("count", COUNT_MIN))
	return int(keep_counts.get(id, COUNT_MIN))


## The building keeps its recipe in the store (as asked, until the colony's reply agrees).
func kept(id: int) -> bool:
	if _asked.has(id):
		return bool(_asked[id]["on"])
	return str(_order(_row(id)).get("mode", "")) == "keep"


func step_make(by: int) -> void:
	var id := _picked_id()
	if id < 0:
		return
	make_counts[id] = clampi(make_count(id) + by, COUNT_MIN, COUNT_MAX)
	_sync(true)


## "Make N": a make order for the stepper's count (replacing any order).
func order_make() -> void:
	var id := _picked_id()
	if id < 0:
		return
	_asked.erase(id)
	_send({"colony": {"op": "craft", "building": id, "count": make_count(id)}})
	_sync(true)


func step_keep(by: int) -> void:
	var id := _picked_id()
	if id < 0:
		return
	var n := clampi(keep_count(id) + by, COUNT_MIN, COUNT_MAX)
	keep_counts[id] = n
	if kept(id):
		_ask_keep(id, true, n)
	_sync(true)


## The Keep checkbox: on keeps the stepper's count in the store, off clears the order.
func set_keep(on: bool) -> void:
	var id := _picked_id()
	if id < 0:
		return
	_ask_keep(id, on, keep_count(id))
	_sync(true)


func cancel_order() -> void:
	var id := _picked_id()
	if id < 0:
		return
	_asked.erase(id)
	_send({"colony": {"op": "craft_cancel", "building": id}})
	_sync(true)


func _ask_keep(id: int, on: bool, n: int) -> void:
	keep_counts[id] = n
	_asked[id] = {"on": on, "count": n, "at": Time.get_ticks_msec() / 1000.0}
	var payload := {"colony": {"op": "craft_keep", "building": id, "count": n}} if on \
		else {"colony": {"op": "craft_cancel", "building": id}}
	_send(payload, func(_r):
		_asked.erase(id)
		_sync(true))


func _send(payload: Dictionary, on_refused := Callable()) -> void:
	if hud != null:
		hud._send(payload, Callable(), on_refused)


# --- the colony reply ---------------------------------------------------------------------------

func _reply() -> Dictionary:
	return hud.reply if hud != null and hud.reply is Dictionary else {}


func _crafting() -> Array:
	var c = _reply().get("crafting")
	return c if c is Array else []


func _stores() -> Array:
	var s = _reply().get("stores")
	return s if s is Array else []


func _row(id: int) -> Dictionary:
	for c in _crafting():
		if c is Dictionary and int(c.get("id", -1)) == id:
			return c
	return {}


static func _order(c: Dictionary) -> Dictionary:
	var o = c.get("order")
	return o if o is Dictionary else {}


## The picked crafting building's id: the pick, else the list's first.
func _picked_id() -> int:
	if not _row(picked_building).is_empty():
		return picked_building
	var all := _crafting()
	if picked_building < 0 and not all.is_empty():
		return int(all[0].get("id", -1))
	return picked_building


## Asked Keep clicks the reply now agrees with, or that waited too long, are let go.
func _settle_asked() -> void:
	var now := Time.get_ticks_msec() / 1000.0
	for id in _asked.keys():
		var a: Dictionary = _asked[id]
		var o := _order(_row(id))
		var agrees: bool = (str(o.get("mode", "")) == "keep" and int(o.get("count", -1)) == int(a["count"])) \
			if bool(a["on"]) else str(o.get("mode", "")) != "keep"
		if agrees or now - float(a["at"]) > ASKED_S:
			_asked.erase(id)


# --- words --------------------------------------------------------------------------------------

## A building's name and id ("Grill #7").
static func building_name(c: Dictionary) -> String:
	var kind := str(c.get("kind", ""))
	return Words.WINDOW["name"].format({"name": Words.BUILDINGS.get(kind, kind.capitalize()), "id": int(c.get("id", -1))})


static func item_name(item: String) -> String:
	return Words.ITEMS.get(item, item.capitalize())


## An amount as the window shows it: whole numbers plain, else at most two decimals ("0.03",
## "0.8", "7.25").
static func amount(x: float) -> String:
	if is_equal_approx(x, roundf(x)):
		return str(int(roundf(x)))
	var s := "%.2f" % x
	while s.ends_with("0"):
		s = s.left(-1)
	return s.trim_suffix(".")


## A recipe's words: [name, one, many].
static func recipe_words(key: String) -> Array:
	return Words.RECIPES.get(key, [key.capitalize(), key, key])


## What a recipe takes, one line ("Raw meat 1 · Wood 0.03 · Water 0.8 L").
static func takes_line(r: Dictionary) -> String:
	var parts := PackedStringArray()
	for t in r.get("takes", []):
		var n := float(t.get("amount", 0.0))
		var unit: Array = Words.UNITS.get(str(t.get("unit", "item")), ["", ""])
		parts.append("%s %s%s" % [item_name(str(t.get("item", ""))), amount(n), unit[0] if is_equal_approx(n, 1.0) else unit[1]])
	return " · ".join(parts)


static func waiting_words(why: String) -> String:
	return Words.CRAFT_WAITING.get(why, why.replace("_", " "))


## A crafting building's one-line status in the list, and whether it is a warning (waiting).
static func status(c: Dictionary) -> Array:
	var W: Dictionary = Words.WINDOW
	if not bool(c.get("built", true)):
		return [W["not_built"], false]
	var o := _order(c)
	if o.is_empty():
		return [W["st_nothing"], false]
	var count := int(o.get("count", 0))
	var remaining := int(o.get("remaining", 0))
	var waiting = c.get("waiting")
	if remaining > 0 and waiting is String and waiting != "":
		return [W["st_waiting"].format({"why": waiting_words(waiting)}), true]
	if str(o.get("mode", "")) == "keep":
		if remaining <= 0:
			return [W["st_kept"].format({"count": count}), false]
		return [W["st_more"].format({"more": remaining}), false]
	if remaining <= 0:
		return [W["st_all"].format({"count": count}), false]
	var made := int(o.get("made", 0))
	var w := recipe_words(str(o.get("recipe", "")))
	return [W["st_made"].format({"made": made, "items": w[1] if made == 1 else w[2], "count": count}), false]


## How many of `item` the colony holds: every store's lots and what lies loose.
func held(item: String) -> float:
	var n := 0.0
	for s in _stores():
		for l in s.get("lots", []):
			if str(l.get("item", "")) == item:
				n += float(l.get("items", 0.0))
	return n


## Everything the colony holds by item, summed over every store (and what lies loose).
func totals(with_loose := true) -> Dictionary:
	var out := {}
	for s in _stores():
		_add_lots(out, s.get("lots", []))
	if with_loose:
		var loose = _reply().get("loose")
		if loose is Array:
			_add_lots(out, loose)
	return out


static func _add_lots(out: Dictionary, lots) -> void:
	if not (lots is Array):
		return
	for l in lots:
		if l is Dictionary:
			var item := str(l.get("item", ""))
			out[item] = float(out.get(item, 0.0)) + float(l.get("items", 0.0))


# --- the list -----------------------------------------------------------------------------------

## The open tab's list: [{key, glyph, name, status, warn}]. Crafting: one row per crafting
## building (key: its id). Inventory: the Overview (key −1), then one row per store (its id).
func list_rows() -> Array:
	var out: Array = []
	if tab == "crafting":
		for c in _crafting():
			if not (c is Dictionary):
				continue
			var st := status(c)
			out.append({"key": int(c.get("id", -1)), "glyph": KIND_GLYPH.get(str(c.get("kind", "")), "craft"),
				"name": building_name(c), "status": st[0], "warn": st[1]})
		return out
	var stores := _stores()
	var all_held := 0.0
	for s in stores:
		all_held += float(s.get("held_items", 0.0))
	var ov: String = Words.WINDOW["overview_status_one"] if stores.size() == 1 else Words.WINDOW["overview_status"]
	out.append({"key": -1, "glyph": "stock", "name": Words.WINDOW["overview"],
		"status": ov.format({"stores": stores.size(), "held": amount(all_held)}), "warn": false})
	for s in stores:
		out.append({"key": int(s.get("id", -1)), "glyph": "store",
			"name": Words.WINDOW["store_name"].format({"id": int(s.get("building", -1))}),
			"status": Words.WINDOW["store_status"].format({"held": amount(float(s.get("held_items", 0.0))),
				"capacity": amount(float(s.get("capacity", 0.0)))}), "warn": false})
	return out


## The key of the open tab's picked row.
func picked_key() -> int:
	if tab == "crafting":
		return _picked_id()
	for s in _stores():
		if int(s.get("id", -1)) == picked_store:
			return picked_store
	return -1


# --- building the frame -------------------------------------------------------------------------

## Show the open tab from the HUD's newest reply; the list and the panel are rebuilt only when
## what they show changed (or `force`).
func _sync(force := false) -> void:
	if not is_node_ready():
		return
	_settle_asked()
	for t in tab_buttons:
		tab_buttons[t].set_pressed_no_signal(t == tab)
		tab_buttons[t].call("_apply_state")
	note.text = Words.WINDOW["note_" + tab]
	var list := list_rows()
	var key := picked_key()
	var lsig := JSON.stringify([tab, key, list])
	if force or lsig != _list_sig:
		_list_sig = lsig
		_fill_list(list, key)
	var psig := JSON.stringify([tab, key, _panel_data(key)])
	if force or psig != _panel_sig:
		_panel_sig = psig
		_fill_panel(key)


## What the panel shows for `key` (its signature).
func _panel_data(key: int) -> Array:
	if tab == "crafting":
		var c := _row(key)
		var o := _order(c)
		return [c, make_count(key), keep_count(key), kept(key), recipes.get(key, ""),
			held(str(o.get("recipe", ""))) if not o.is_empty() else 0.0]
	return [_stores(), _reply().get("loose")]


func _clear(box: Node) -> void:
	for c in box.get_children():
		box.remove_child(c)
		c.queue_free()


func _fill_list(list: Array, key: int) -> void:
	_clear(rows)
	if list.is_empty():
		rows.add_child(_note(Words.WINDOW["none_crafting"] if tab == "crafting" else Words.WINDOW["none_stores"]))
		return
	for r in list:
		rows.add_child(_list_row(r, int(r["key"]) == key))


## A list row (round 7's `.blist .row`): the glyph and the name, the status under the name.
func _list_row(r: Dictionary, selected: bool) -> BaseButton:
	var b := Kit.button(&"ListRow", "", true)
	b.name = "Row_%d" % int(r["key"])
	b.focus_mode = Control.FOCUS_NONE
	b.action_mode = BaseButton.ACTION_MODE_BUTTON_PRESS
	b.set_pressed_no_signal(selected)
	b.set_meta("key", int(r["key"]))
	var content := Kit.content(b)
	content.add_theme_constant_override("separation", 14)
	var g := _glyph(str(r["glyph"]), Color.WHITE if selected else LABELS)
	g.size_flags_vertical = Control.SIZE_SHRINK_BEGIN
	content.add_child(g)
	var col := VBoxContainer.new()
	col.mouse_filter = Control.MOUSE_FILTER_IGNORE
	col.add_theme_constant_override("separation", 0)
	col.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	var n := NeonLabel.new()
	n.name = "Name"
	n.text = str(r["name"])
	n.look = &"ListText"
	n.pressed_look = &"ListTextSelected"
	n.mouse_filter = Control.MOUSE_FILTER_IGNORE
	col.add_child(n)
	var s := Kit.label(str(r["status"]), &"SmallTextLabel")
	s.name = "Status"
	s.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	if bool(r["warn"]):
		s.add_theme_color_override("font_color", WARM)
	elif selected:
		s.theme_type_variation = &"SmallText"
	col.add_child(s)
	content.add_child(col)
	b.pressed.connect(pick_row.bind(int(r["key"])))
	return b


func _fill_panel(key: int) -> void:
	_clear(panel)
	if tab == "crafting":
		var c := _row(key)
		if not c.is_empty():
			_crafting_panel(c)
		return
	if key < 0:
		_overview_panel()
	else:
		for s in _stores():
			if int(s.get("id", -1)) == key:
				_store_panel(s)


# --- the Crafting panel (round 7) ---------------------------------------------------------------

func _crafting_panel(c: Dictionary) -> void:
	var W: Dictionary = Words.WINDOW
	var id := int(c.get("id", -1))
	var title := _chrome(building_name(c), INK)
	title.name = "Title"
	panel.add_child(title)
	if not bool(c.get("built", true)):
		panel.add_child(_note(W["not_built"]))
	panel.add_child(_chrome(W["recipes"], LABELS))
	var list: Array = c.get("recipes", []) if c.get("recipes") is Array else []
	var order := _order(c)
	var pick := str(recipes.get(id, order.get("recipe", list[0].get("key", "") if not list.is_empty() else "")))
	for r in list:
		panel.add_child(_recipe_row(id, r, str(r.get("key", "")) == pick))
	panel.add_child(_rule())
	# The order: Make N and Keep N in the store.
	var make := _hbox("Make")
	make.add_child(_chrome(W["make"], LABELS))
	make.add_child(_stepper("MakeCount", make_count(id), step_make))
	make.add_child(_spacer())
	var go := Kit.button(&"MainButton", W["order"])
	go.name = "Order"
	go.focus_mode = Control.FOCUS_NONE
	go.action_mode = BaseButton.ACTION_MODE_BUTTON_PRESS
	go.pressed.connect(order_make)
	make.add_child(go)
	panel.add_child(make)
	var keep := _hbox("Keep")
	var box := Kit.checkbox(W["keep"])
	box.name = "KeepBox"
	box.focus_mode = Control.FOCUS_NONE
	box.action_mode = BaseButton.ACTION_MODE_BUTTON_PRESS
	box.set_pressed_no_signal(kept(id))
	box.toggled.connect(set_keep)
	keep.add_child(box)
	keep.add_child(_stepper("KeepCount", keep_count(id), step_keep))
	keep.add_child(Kit.label(W["in_store"], &"ListText"))
	panel.add_child(keep)
	panel.add_child(_rule())
	_queue(c)


## A recipe row (round 7's `.rc`): glyph, name and work time; what it takes under them.
func _recipe_row(id: int, r: Dictionary, selected: bool) -> BaseButton:
	var key := str(r.get("key", ""))
	var b := Kit.button(&"ListRow", "", true)
	b.name = "Recipe_" + key
	b.focus_mode = Control.FOCUS_NONE
	b.action_mode = BaseButton.ACTION_MODE_BUTTON_PRESS
	b.set_pressed_no_signal(selected)
	var content := Kit.content(b)
	content.add_theme_constant_override("separation", 14)
	content.add_child(_glyph(RECIPE_GLYPH.get(key, "craft"), Color.WHITE if selected else LABELS))
	var col := VBoxContainer.new()
	col.mouse_filter = Control.MOUSE_FILTER_IGNORE
	col.add_theme_constant_override("separation", 0)
	col.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	var top := HBoxContainer.new()
	top.mouse_filter = Control.MOUSE_FILTER_IGNORE
	var n := NeonLabel.new()
	n.text = recipe_words(key)[0]
	n.look = &"ListText"
	n.pressed_look = &"ListTextSelected"
	n.mouse_filter = Control.MOUSE_FILTER_IGNORE
	n.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	top.add_child(n)
	var minutes := Kit.label(Words.WINDOW["minutes"].format({"n": roundi(float(r.get("work_min", 0.0)))}),
		&"SmallText" if selected else &"SmallTextLabel")
	minutes.name = "Time"
	top.add_child(minutes)
	col.add_child(top)
	var takes := Kit.label(takes_line(r), &"SmallText" if selected else &"SmallTextLabel")
	takes.name = "Takes"
	col.add_child(takes)
	content.add_child(col)
	b.pressed.connect(func():
		recipes[id] = key
		_sync(true))
	return b


## The queue (Make) or the store (Keep): ordered and made, the one being made, why it waits.
func _queue(c: Dictionary) -> void:
	var W: Dictionary = Words.WINDOW
	var o := _order(c)
	var keep := str(o.get("mode", "")) == "keep"
	var count := int(o.get("count", 0))
	var remaining := int(o.get("remaining", 0))
	var w := recipe_words(str(o.get("recipe", "")))
	var head := _hbox("QueueHead")
	head.add_child(_chrome(W["store"] if keep else W["queue"], LABELS))
	head.add_child(_spacer())
	var active := not o.is_empty() and (keep or remaining > 0)
	if active:
		var cancel := Kit.button(&"SecondaryButton", W["cancel"])
		cancel.name = "Cancel"
		cancel.focus_mode = Control.FOCUS_NONE
		cancel.action_mode = BaseButton.ACTION_MODE_BUTTON_PRESS
		cancel.pressed.connect(cancel_order)
		head.add_child(cancel)
	else:
		# The head keeps the Cancel button's height, so the lines under it do not move.
		head.custom_minimum_size.y = 54
	panel.add_child(head)
	if o.is_empty():
		panel.add_child(_note(W["nothing"], "State"))
		return
	if remaining <= 0:
		var done := _hbox("Done")
		done.add_child(_tick_box())
		done.add_child(Kit.label(W["kept"].format({"count": count, "items": w[1] if count == 1 else w[2]}) if keep
			else W["all_made"].format({"count": count}), &"ListText"))
		done.get_child(1).name = "State"
		panel.add_child(done)
		panel.add_child(_note(W["kept_more"] if keep else W["carried"]))
		return
	var line := Kit.label(W["have"].format({"have": maxi(count - remaining, 0), "more": remaining}) if keep
		else W["ordered"].format({"count": count, "made": int(o.get("made", 0))}), &"ListText")
	line.name = "State"
	panel.add_child(line)
	var making = c.get("making")
	var waiting = c.get("waiting")
	if making is Dictionary:
		var who := Words.who(int(making.get("colonist", -1)))
		var m := Kit.label(W["making"].format({"item": w[1], "n": int(o.get("made", 0)) + 1, "who": who}), &"SmallText")
		m.name = "Making"
		panel.add_child(m)
		var dots := Kit.dot_row(float(making.get("progress", 0.0)), 300)
		dots.name = "Progress"
		dots.size_flags_horizontal = Control.SIZE_SHRINK_BEGIN
		panel.add_child(dots)
	if waiting is String and waiting != "":
		var wl := Kit.label(W["waiting"].format({"why": waiting_words(waiting)}), &"WarningText")
		wl.name = "Waiting"
		wl.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
		panel.add_child(wl)
	panel.add_child(_brought(c))


## The current one's inputs as chips: brought (a tick), missing (a dash, in warm), or not yet
## brought (no mark).
func _brought(c: Dictionary) -> Control:
	var box := HFlowContainer.new()
	box.name = "Brought"
	box.mouse_filter = Control.MOUSE_FILTER_IGNORE
	box.add_theme_constant_override("h_separation", 8)
	box.add_theme_constant_override("v_separation", 8)
	var held_now: Array = c.get("inputs_held", []) if c.get("inputs_held") is Array else []
	var missing: String = WAIT_ITEM.get(str(c.get("waiting", "")), "")
	var order := _order(c)
	var recipe := {}
	for r in c.get("recipes", []):
		if str(r.get("key", "")) == str(order.get("recipe", "")):
			recipe = r
	for t in recipe.get("takes", []):
		var item := str(t.get("item", ""))
		var chip := Kit.button(&"Chip", "")
		chip.name = "Chip_" + item
		chip.mouse_filter = Control.MOUSE_FILTER_IGNORE
		var content := Kit.content(chip)
		var text := Kit.label(item_name(item), &"SmallText")
		if item in held_now:
			content.add_child(_glyph("tick", ACCENT, 2))
			chip.set_meta("mark", "brought")
		elif item == missing:
			content.add_child(_glyph("dash", WARM, 2))
			text.add_theme_color_override("font_color", WARM)
			chip.set_meta("mark", "missing")
		else:
			chip.set_meta("mark", "")
		content.add_child(text)
		box.add_child(chip)
	return box


# --- the Inventory panels -----------------------------------------------------------------------

func _overview_panel() -> void:
	var W: Dictionary = Words.WINDOW
	var stores := _stores()
	var all_held := 0.0
	for s in stores:
		all_held += float(s.get("held_items", 0.0))
	var title := _chrome(W["overview"], INK)
	title.name = "Title"
	panel.add_child(title)
	var ov: String = W["overview_status_one"] if stores.size() == 1 else W["overview_status"]
	panel.add_child(_note(ov.format({"stores": stores.size(), "held": amount(all_held)})))
	panel.add_child(_rule())
	_holdings(totals())
	var loose := 0.0
	for l in (_reply().get("loose") if _reply().get("loose") is Array else []):
		loose += float(l.get("items", 0.0))
	if loose > 0.0:
		panel.add_child(_note(W["loose"].format({"n": amount(loose)})))


func _store_panel(s: Dictionary) -> void:
	var W: Dictionary = Words.WINDOW
	var title := _chrome(W["store_name"].format({"id": int(s.get("building", -1))}), INK)
	title.name = "Title"
	panel.add_child(title)
	var h := float(s.get("held_items", 0.0))
	var cap := float(s.get("capacity", 0.0))
	panel.add_child(_note(W["store_status"].format({"held": amount(h), "capacity": amount(cap)})))
	var fill := Kit.dot_row(h / cap if cap > 0.0 else 0.0, 300)
	fill.name = "Fill"
	fill.size_flags_horizontal = Control.SIZE_SHRINK_BEGIN
	panel.add_child(fill)
	panel.add_child(_rule())
	var lots := {}
	_add_lots(lots, s.get("lots", []))
	_holdings(lots)


## "Holds" and one row per item (name, amount), by name; "Nothing held." for none.
func _holdings(by_item: Dictionary) -> void:
	panel.add_child(_chrome(Words.WINDOW["holds"], LABELS))
	var items := by_item.keys().filter(func(k): return float(by_item[k]) > 0.0)
	if items.is_empty():
		panel.add_child(_note(Words.WINDOW["empty"], "Empty"))
		return
	items.sort_custom(func(a, b): return item_name(a) < item_name(b))
	var list := VBoxContainer.new()
	list.name = "Holds"
	list.mouse_filter = Control.MOUSE_FILTER_IGNORE
	list.add_theme_constant_override("separation", 2)
	for item in items:
		var row := HBoxContainer.new()
		row.name = "Item_" + str(item).replace(" ", "_")
		row.mouse_filter = Control.MOUSE_FILTER_IGNORE
		row.custom_minimum_size = Vector2(0, 30)
		var n := Kit.label(item_name(item), &"ListText")
		n.name = "Name"
		n.size_flags_horizontal = Control.SIZE_EXPAND_FILL
		row.add_child(n)
		var a := Kit.label(amount(float(by_item[item])), &"ListText")
		a.name = "Amount"
		a.add_theme_color_override("font_color", INK)
		a.horizontal_alignment = HORIZONTAL_ALIGNMENT_RIGHT
		row.add_child(a)
		list.add_child(row)
	panel.add_child(list)


# --- small parts --------------------------------------------------------------------------------

func _chrome(text: String, color: Color) -> Label:
	var l := Kit.label(text, &"ChromeLabel")
	l.uppercase = true
	l.add_theme_color_override("font_color", color)
	return l


func _note(text: String, node_name := "") -> Label:
	var l := Kit.label(text, &"SmallTextLabel")
	l.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	if node_name != "":
		l.name = node_name
	return l


func _hbox(node_name: String) -> HBoxContainer:
	var h := HBoxContainer.new()
	h.name = node_name
	h.mouse_filter = Control.MOUSE_FILTER_IGNORE
	h.add_theme_constant_override("separation", 12)
	return h


func _spacer() -> Control:
	var s := Control.new()
	s.mouse_filter = Control.MOUSE_FILTER_IGNORE
	s.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	return s


## A dotted rule in the line colour (round 7's `.hsep`).
func _rule() -> Panel:
	var p := Panel.new()
	p.mouse_filter = Control.MOUSE_FILTER_IGNORE
	p.custom_minimum_size = Vector2(0, 3)
	p.add_theme_stylebox_override("panel", Dashes.new())
	return p


func _glyph(glyph: String, color: Color, px := 3) -> NeonPixels:
	var g := NeonPixels.new()
	g.pixels = NeonGlyphs.pixels(glyph)
	g.pixel_size = px
	g.color = color
	g.mouse_filter = Control.MOUSE_FILTER_IGNORE
	g.size_flags_vertical = Control.SIZE_SHRINK_CENTER
	return g


## The checked checkbox before a finished order's line (round 7's done state).
func _tick_box() -> Control:
	var box := Kit.checkbox("")
	box.set_pressed_no_signal(true)
	box.mouse_filter = Control.MOUSE_FILTER_IGNORE
	box.focus_mode = Control.FOCUS_NONE
	return box


## − n + (round 7's stepper: two keycaps around the count).
func _stepper(node_name: String, n: int, step: Callable) -> HBoxContainer:
	var h := _hbox(node_name)
	h.add_theme_constant_override("separation", 6)
	h.add_child(_keycap("Minus", "-", step.bind(-1)))
	var count := Kit.label(str(n), &"BodyText")
	count.name = "Count"
	count.custom_minimum_size.x = 44
	count.horizontal_alignment = HORIZONTAL_ALIGNMENT_CENTER
	count.add_theme_color_override("font_color", INK)
	h.add_child(count)
	h.add_child(_keycap("Plus", "+", step.bind(1)))
	return h


func _keycap(node_name: String, text: String, on_press: Callable) -> BaseButton:
	var b := BaseButton.new()
	b.set_script(load("res://ui/neon/neon_button.gd"))
	b.name = node_name
	b.focus_mode = Control.FOCUS_NONE
	b.action_mode = BaseButton.ACTION_MODE_BUTTON_PRESS
	b.size_flags_vertical = Control.SIZE_SHRINK_CENTER
	b.add_child(Kit.label(" %s " % text, &"Keycap"))
	b.pressed.connect(on_press)
	return b
