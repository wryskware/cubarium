extends SceneTree
## COLONY-WINDOW: the colony window (Crafting and Inventory tabs) inside the colony HUD, against
## recorded colony replies shaped as /build/scratch/COLONY-WINDOW/interface.md says
## (tests/colony_fixtures/reply_colony_crafting.json, reply_building_at_*.json), with a fake
## session and no renderer, headless:
##   scripts/hidden.sh godot --headless --path game --script res://tests/colony_window_test.gd
## Expectations are worked by hand from the fixture: the grill (7) making its second of three
## meals, the workbench (9) waiting for stone, three stores and one loose lot.

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const Win := preload("res://ui/colony/colony_window.gd")
const FIX := "res://tests/colony_fixtures/"

var failures := 0


class FakeSession:
	extends RefCounted
	var replies := {}
	var queries: Array = []
	var edits: Array = []
	var edit_reply := {"ok": true, "error": null}
	var _next := 0
	var _answers := {}
	func query(name: String, _args) -> Variant:
		return replies.get(name, {"error": "unknown query %s" % name})
	func query_send(name: String, args) -> int:
		queries.append([name, args])
		return _ticket(query(name, args))
	func edit_send(payload: Dictionary) -> int:
		edits.append(payload.duplicate(true))
		return _ticket(edit_reply)
	func take_reply(ticket: int) -> Dictionary:
		var a: Dictionary = _answers.get(ticket, {"state": "lost", "why": "unknown"})
		_answers.erase(ticket)
		return a
	func _ticket(r) -> int:
		_next += 1
		_answers[_next] = {"state": "ready", "reply": r}
		return _next
	func status() -> Dictionary:
		return {"tick": 72020, "paused": true, "speed": 1.0}


class FakeView:
	extends RefCounted
	func free_pick() -> Dictionary:
		return {}
	func world_screen(_p: Vector3) -> Vector2:
		return Vector2(-1, -1)
	func animal_screen(_id: int) -> Vector2:
		return Vector2(-1, -1)
	func set_focus(_p: Vector3) -> void:
		pass
	func follow(_id: int) -> void:
		pass
	func free_focus() -> Variant:
		return Vector3(80, 40, 80)


func _initialize() -> void:
	await test_open_and_close()
	await test_key_three_is_free()
	await test_crafting_list_and_grill_panel()
	await test_workbench_waiting()
	await test_make_order()
	await test_keep_order()
	await test_refused_keep()
	await test_order_states()
	await test_inventory_overview()
	await test_one_store()
	await test_building_at()
	await test_many_stores_scroll()
	await test_older_reply()
	print("colony_window_test: all passed" if failures == 0 else "colony_window_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


# --- open and close -----------------------------------------------------------------------------

## Key 3 and the Crafting row open and close it, Esc and Close close it; it and the plan view
## are never open together; an inactive HUD opens nothing.
func test_open_and_close() -> void:
	var h := await make_hud()
	var hud = h[0]
	var w: ColonyWindow = hud.window
	check(not w.visible, "closed at first")
	check(hud.tool_key(key(KEY_3)), "3 is the HUD's")
	check(w.visible and hud.crafting_row.button_pressed, "3 opens it, the Crafting row selected")
	check(w.tab == "crafting", "it opens on Crafting")
	hud.tool_key(key(KEY_3))
	check(not w.visible and not hud.crafting_row.button_pressed, "3 again closes it")
	hud.crafting_row.button_pressed = true
	check(w.visible, "the Crafting row opens it")
	check(hud.escape() and not w.visible, "Esc closes it (and says so)")
	hud.set_window_open(true)
	(w.close_button as BaseButton).pressed.emit()
	check(not w.visible and not hud.crafting_row.button_pressed, "Close closes it")
	hud.set_window_open(true)
	hud.set_plan_open(true)
	check(not w.visible and hud.plan_open(), "the plan view closes it")
	hud.set_window_open(true)
	check(w.visible and not hud.plan_open(), "it closes the plan view")
	hud.set_active(false)
	check(not w.visible, "leaving colony mode closes it")
	hud.set_window_open(true)
	check(not w.visible, "an inactive HUD opens nothing")
	done(hud)


## 3 opens the window and nothing else outside the plan view: no other HUD binding has it.
func test_key_three_is_free() -> void:
	var Bindings := preload("res://ui/colony/colony_bindings.gd")
	for action in Bindings.KEYS:
		if action != "colony_window":
			check(not (KEY_3 in Bindings.KEYS[action]), "3 is free of %s" % action)
		for k in Bindings.KEYS[action]:
			check(not (int(k) >= KEY_F1 and int(k) <= KEY_F12), "%s has no F key" % action)


# --- Crafting -----------------------------------------------------------------------------------

func test_crafting_list_and_grill_panel() -> void:
	var h := await make_hud()
	var hud = h[0]
	var w: ColonyWindow = hud.window
	hud.set_window_open(true)
	var list := w.list_rows()
	check(list.size() == 2, "a row per crafting building (%d)" % list.size())
	check_row(list[0], 7, "Grill #7", "1 meal of 3 made", false)
	check_row(list[1], 9, "Workbench #9", "waiting · no stone in the store", true)
	check(w.rows.get_child_count() == 2 and (w.rows.get_child(0) as BaseButton).button_pressed,
		"the first row is picked when none is")
	check(text(w.panel, "Title") == "Grill #7", "the grill's panel (%s)" % text(w.panel, "Title"))
	var recipe := w.panel.find_child("Recipe_meal", true, false)
	check(recipe != null and (recipe as BaseButton).button_pressed, "its one recipe, picked")
	check(text(recipe, "Takes") == "Raw meat 1 · Wood 0.03 · Water 0.8 L", "what a meal takes (%s)" % text(recipe, "Takes"))
	check(text(recipe, "Time") == "24 min", "a meal's work (%s)" % text(recipe, "Time"))
	check(text(w.panel, "State") == "Ordered 3 · made 1", "ordered and made (%s)" % text(w.panel, "State"))
	check(text(w.panel, "Making") == "Making meal 2 · colonist 9001", "who is making which (%s)" % text(w.panel, "Making"))
	var dots := w.panel.find_child("Progress", true, false)
	check(dots != null and is_equal_approx(float(dots.get("value")), 0.4), "how far along")
	check(w.panel.find_child("Waiting", true, false) == null, "not waiting")
	check(w.panel.find_child("Cancel", true, false) != null, "an order can be cancelled")
	check(chips(w) == {"meat": "brought", "wood": "brought", "water": ""}, "what has been brought (%s)" % str(chips(w)))
	done(hud)


func test_workbench_waiting() -> void:
	var h := await make_hud()
	var hud = h[0]
	var w: ColonyWindow = hud.window
	hud.set_window_open(true)
	(w.rows.get_child(1) as BaseButton).pressed.emit()
	check(w.picked_building == 9 and text(w.panel, "Title") == "Workbench #9", "a row click picks the workbench")
	var recipe := w.panel.find_child("Recipe_spear", true, false)
	check(text(recipe, "Takes") == "Wood 1 · Stone 1 cell", "what a spear takes (%s)" % text(recipe, "Takes"))
	check(text(w.panel, "Waiting") == "Waiting · no stone in the store", "why it waits (%s)" % text(w.panel, "Waiting"))
	check(w.panel.find_child("Making", true, false) == null, "nobody making one")
	check(chips(w) == {"wood": "brought", "stone": "missing"}, "stone missing, wood brought (%s)" % str(chips(w)))
	check(text(w.panel, "State") == "Ordered 5 · made 2", "ordered and made (%s)" % text(w.panel, "State"))
	done(hud)


## Make N: the stepper sets N (1 to 99); Order sends exactly the contract's `craft`.
func test_make_order() -> void:
	var h := await make_hud()
	var hud = h[0]
	var s: FakeSession = h[1]
	var w: ColonyWindow = hud.window
	hud.set_window_open(true)
	press(w, "MakeCount/Minus")
	check(count(w, "MakeCount") == "1", "the count stops at 1")
	press(w, "MakeCount/Plus")
	press(w, "MakeCount/Plus")
	check(count(w, "MakeCount") == "3", "+ twice: 3 (%s)" % count(w, "MakeCount"))
	check(s.edits.is_empty(), "stepping sends nothing")
	press(w, "Order")
	check(s.edits == [{"colony": {"op": "craft", "building": 7, "count": 3}}], "Order: craft 3 at the grill (%s)" % str(s.edits))
	for i in 120:
		press(w, "MakeCount/Plus")
	check(count(w, "MakeCount") == "99", "the count stops at 99")
	# Each building keeps its own count.
	w.pick_row(9)
	check(count(w, "MakeCount") == "1", "the workbench's own count")
	done(hud)


## Keep N in the store: ticking sends `craft_keep` with the count; stepping while kept sends it
## again; unticking and Cancel send `craft_cancel`. The tick holds while the colony's reply
## catches up, and follows the reply once it does.
func test_keep_order() -> void:
	var h := await make_hud()
	var hud = h[0]
	var s: FakeSession = h[1]
	var w: ColonyWindow = hud.window
	hud.set_window_open(true)
	for i in 3:
		press(w, "KeepCount/Plus")
	check(s.edits.is_empty() and count(w, "KeepCount") == "4", "not kept: stepping sends nothing")
	toggle(w, "KeepBox", true)
	check(s.edits == [{"colony": {"op": "craft_keep", "building": 7, "count": 4}}], "tick: keep 4 (%s)" % str(s.edits))
	hud.refresh()  # the reply still says make: the tick holds until it agrees
	check(box(w).button_pressed and w.kept(7), "the tick holds while the reply catches up")
	set_order(s, 7, {"recipe": "meal", "mode": "keep", "count": 4, "made": 0, "remaining": 2})
	hud.refresh()
	check(w._asked.is_empty() and box(w).button_pressed, "the reply agrees: kept")
	check(text(w.panel, "State") == "2 in the store · making 2 more", "the store line (%s)" % text(w.panel, "State"))
	s.edits.clear()
	press(w, "KeepCount/Plus")
	check(s.edits == [{"colony": {"op": "craft_keep", "building": 7, "count": 5}}], "kept: + sends keep 5 (%s)" % str(s.edits))
	s.edits.clear()
	toggle(w, "KeepBox", false)
	check(s.edits == [{"colony": {"op": "craft_cancel", "building": 7}}], "untick: cancel (%s)" % str(s.edits))
	s.edits.clear()
	press(w, "Cancel")
	check(s.edits == [{"colony": {"op": "craft_cancel", "building": 7}}], "Cancel: cancel (%s)" % str(s.edits))
	done(hud)


func test_refused_keep() -> void:
	var h := await make_hud()
	var hud = h[0]
	var s: FakeSession = h[1]
	var w: ColonyWindow = hud.window
	s.edit_reply = {"ok": false, "error": "not built"}
	hud.set_window_open(true)
	toggle(w, "KeepBox", true)
	await process_frame
	check(not w.kept(7) and not box(w).button_pressed, "a refused keep is taken back")
	done(hud)


## Every queue state round 7 draws, in the list and the panel.
func test_order_states() -> void:
	var h := await make_hud()
	var hud = h[0]
	var s: FakeSession = h[1]
	var w: ColonyWindow = hud.window
	hud.set_window_open(true)
	set_order(s, 7, {"recipe": "meal", "mode": "keep", "count": 4, "made": 3, "remaining": 0}, null, null)
	hud.refresh()
	check(w.list_rows()[0]["status"] == "4 in the store", "kept, full: list (%s)" % w.list_rows()[0]["status"])
	check(text(w.panel, "State") == "4 meals in the store.", "kept, full: panel (%s)" % text(w.panel, "State"))
	check(w.panel.find_child("Cancel", true, false) != null, "a keep order can be cancelled")
	set_order(s, 7, {"recipe": "meal", "mode": "make", "count": 3, "made": 3, "remaining": 0}, null, null)
	hud.refresh()
	check(w.list_rows()[0]["status"] == "all 3 made", "all made: list (%s)" % w.list_rows()[0]["status"])
	check(text(w.panel, "State") == "All 3 made.", "all made: panel (%s)" % text(w.panel, "State"))
	check(w.panel.find_child("Cancel", true, false) == null, "nothing left to cancel")
	set_order(s, 7, null, null, null)
	hud.refresh()
	check(w.list_rows()[0]["status"] == "nothing ordered", "no order: list")
	check(text(w.panel, "State") == "Nothing ordered.", "no order: panel (%s)" % text(w.panel, "State"))
	check(w.panel.find_child("Brought", true, false) == null, "no order: no chips")
	set_order(s, 7, {"recipe": "meal", "mode": "make", "count": 2, "made": 1, "remaining": 1}, null, "nobody_free")
	hud.refresh()
	check(w.list_rows()[0]["status"] == "waiting · nobody is free" and w.list_rows()[0]["warn"], "nobody free: list")
	check(text(w.panel, "Waiting") == "Waiting · nobody is free", "nobody free: panel")
	var c: Dictionary = s.replies["colony"]["crafting"][0]
	c["built"] = false
	hud.refresh()
	check(w.list_rows()[0]["status"] == "not built yet", "not built: list")
	done(hud)


# --- Inventory ----------------------------------------------------------------------------------

func test_inventory_overview() -> void:
	var h := await make_hud()
	var hud = h[0]
	var w: ColonyWindow = hud.window
	hud.set_window_open(true, "inventory")
	check(w.tab == "inventory" and (w.tab_buttons["inventory"] as BaseButton).button_pressed, "the Inventory tab")
	var list := w.list_rows()
	check(list.size() == 4, "the Overview and a row per store (%d)" % list.size())
	check_row(list[0], -1, "Overview", "3 stores · 26.5 held", false)
	check_row(list[1], 12, "Store #11", "7 of 40 held", false)
	check_row(list[2], 14, "Store #13", "13.5 of 40 held", false)
	check_row(list[3], 16, "Store #15", "6 of 40 held", false)
	check((w.rows.get_child(0) as BaseButton).button_pressed, "the Overview is picked first")
	check(holds(w) == [["Film", "4"], ["Fruit", "6"], ["Meal", "2"], ["Raw meat", "2"], ["Scrap metal", "2"],
		["Spoil", "0.38"], ["Stone", "3"], ["Wood", "7.5"]], "everything summed, loose too (%s)" % str(holds(w)))
	var said_loose := false
	for l in w.panel.find_children("*", "Label", true, false):
		said_loose = said_loose or (l as Label).text == "With 0.38 lying loose outside the stores."
	check(said_loose, "the loose share is said")
	# The Crafting tab keeps its own pick.
	w.pick_tab("crafting")
	check(text(w.panel, "Title") == "Grill #7", "back on Crafting")
	done(hud)


func test_one_store() -> void:
	var h := await make_hud()
	var hud = h[0]
	var w: ColonyWindow = hud.window
	hud.set_window_open(true, "inventory")
	(w.rows.get_child(2) as BaseButton).pressed.emit()
	check(w.picked_store == 14 and text(w.panel, "Title") == "Store #13", "a row click picks the store")
	check(holds(w) == [["Fruit", "2"], ["Meal", "2"], ["Raw meat", "2"], ["Wood", "7.5"]],
		"its lots, one row an item (%s)" % str(holds(w)))
	var fill := w.panel.find_child("Fill", true, false)
	check(fill != null and is_equal_approx(float(fill.get("value")), 13.5 / 40.0), "how full")
	var s: FakeSession = h[1]
	s.replies["colony"]["stores"][1]["lots"] = []
	hud.refresh()
	check(text(w.panel, "Empty") == "Nothing held.", "an empty store")
	done(hud)


# --- the world click ----------------------------------------------------------------------------

## A click that picked no animal asks `building_at` with the cell; a crafting building opens the
## window on its panel, a store on its contents; anything else leaves it be.
func test_building_at() -> void:
	var h := await make_hud()
	var hud = h[0]
	var s: FakeSession = h[1]
	var w: ColonyWindow = hud.window
	s.replies["building_at"] = fixture("reply_building_at_grill.json")
	w.picked_building = 9
	hud.pick_building_at(Vector3i(40, 9, 12))
	check(s.queries.back() == ["building_at", {"cell": [40, 9, 12]}], "asks building_at with the cell (%s)" % str(s.queries.back()))
	await process_frame
	check(w.visible and w.tab == "crafting" and w.picked_building == 7, "the grill's panel opens")
	check(text(w.panel, "Title") == "Grill #7" and hud.crafting_row.button_pressed, "on the grill, the row selected")
	s.replies["building_at"] = fixture("reply_building_at_store.json")
	hud.pick_building_at(Vector3i(50, 9, 12))
	await process_frame
	check(w.tab == "inventory" and w.picked_store == 14 and text(w.panel, "Title") == "Store #13", "a store opens its contents")
	hud.set_window_open(false)
	for r in [null, {"error": "unknown query building_at"}, {"id": 3, "kind": "shelter", "crafting": false, "store": false}]:
		s.replies["building_at"] = r
		hud.pick_building_at(Vector3i(1, 2, 3))
		await process_frame
		check(not w.visible, "nothing opens for %s" % str(r))
	var n := s.queries.size()
	hud.pick_building_at(Vector3i(-1, -1, -1))
	check(s.queries.size() == n, "the sky asks nothing")
	hud.set_plan_open(true)
	hud.pick_building_at(Vector3i(40, 9, 12))
	check(s.queries.size() == n, "inside the plan view nothing is asked")
	done(hud)


## Sixty stores: a row each in a list that scrolls; the window keeps its size.
func test_many_stores_scroll() -> void:
	var h := await make_hud()
	var hud = h[0]
	var s: FakeSession = h[1]
	var w: ColonyWindow = hud.window
	hud.set_window_open(true, "inventory")
	await process_frame
	var before := (w.frame as Control).size
	var many: Array = []
	for i in 60:
		many.append({"id": 100 + i, "building": 200 + i, "capacity": 40.0, "held_items": 1.0,
			"lots": [{"id": 1000 + i, "item": "wood", "items": 1.0}]})
	s.replies["colony"]["stores"] = many
	hud.refresh()
	await process_frame
	await process_frame
	check(w.rows.get_child_count() == 61, "the Overview and 60 stores (%d)" % w.rows.get_child_count())
	check((w.frame as Control).size == before, "the window keeps its size (%s, was %s)" % [w.frame.size, before])
	check(w.rows.size.y > w.list_scroll.size.y, "the list is taller than its room: it scrolls")
	var r := Rect2(w.frame.global_position, w.frame.size)
	check(Rect2(Vector2.ZERO, Vector2(1920, 1080)).encloses(r), "on screen (%s)" % r)
	check(holds(w) == [["Spoil", "0.38"], ["Wood", "60"]], "summed (%s)" % str(holds(w)))
	done(hud)


## A reply from before the crafting field (absent: none) shows no buildings, without errors.
func test_older_reply() -> void:
	var h := await make_hud(fixture("reply_colony.json"))
	var hud = h[0]
	var w: ColonyWindow = hud.window
	hud.set_window_open(true)
	check(w.list_rows().is_empty() and text(w.rows, "") == "No crafting buildings yet.", "no crafting buildings")
	check(w.panel.get_child_count() == 0, "an empty panel")
	done(hud)


# --- helpers ------------------------------------------------------------------------------------

func make_hud(colony = null) -> Array:
	var s := FakeSession.new()
	s.replies["summary"] = {"voxel_m": 0.125, "width": 512}
	s.replies["colony"] = colony if colony != null else fixture("reply_colony_crafting.json")
	var hud = HudScene.instantiate()
	# A 1920 × 1080 screen (the headless root is 64 px square).
	var screen := Control.new()
	screen.size = Vector2(1920, 1080)
	root.add_child(screen)
	screen.add_child(hud)
	await process_frame
	hud.setup(s, FakeView.new())
	hud.set_active(true)
	hud.refresh()
	return [hud, s]


func done(hud) -> void:
	hud.get_parent().queue_free()
	await process_frame


func fixture(name: String) -> Variant:
	return JSON.parse_string(FileAccess.get_file_as_string(FIX + name))


func set_order(s: FakeSession, id: int, order, making = "keep", waiting = "keep") -> void:
	for c in s.replies["colony"]["crafting"]:
		if int(c["id"]) == id:
			c["order"] = order
			if not (making is String and making == "keep"):
				c["making"] = making
			if not (waiting is String and waiting == "keep"):
				c["waiting"] = waiting
	# A new reply each read, as the session's are.
	s.replies["colony"] = s.replies["colony"].duplicate(true)


func key(code: Key) -> InputEventKey:
	var e := InputEventKey.new()
	e.physical_keycode = code
	e.keycode = code
	e.pressed = true
	return e


func press(w: ColonyWindow, path: String) -> void:
	var parts := path.split("/")
	var n: Node = w.panel.find_child(parts[0], true, false)
	for i in range(1, parts.size()):
		n = n.get_node(parts[i]) if n != null else null
	check(n != null, "found %s" % path)
	if n != null:
		(n as BaseButton).pressed.emit()


func toggle(w: ColonyWindow, name: String, on: bool) -> void:
	var b := w.panel.find_child(name, true, false) as BaseButton
	check(b != null, "found %s" % name)
	if b != null:
		b.button_pressed = on


func box(w: ColonyWindow) -> BaseButton:
	return w.panel.find_child("KeepBox", true, false) as BaseButton


func count(w: ColonyWindow, stepper: String) -> String:
	var n := w.panel.find_child(stepper, true, false)
	return (n.get_node("Count") as Label).text if n != null else ""


## The text of the first Label named `name` under `at` ("" any Label).
func text(at: Node, name: String) -> String:
	if at == null:
		return ""
	for l in at.find_children("*", "Label", true, false):
		if name == "" or l.name == name:
			return (l as Label).text
	return ""


func chips(w: ColonyWindow) -> Dictionary:
	var out := {}
	var b := w.panel.find_child("Brought", true, false)
	if b == null:
		return out
	for c in b.get_children():
		out[str(c.name).trim_prefix("Chip_")] = c.get_meta("mark")
	return out


func holds(w: ColonyWindow) -> Array:
	var out: Array = []
	var list := w.panel.find_child("Holds", true, false)
	if list == null:
		return out
	for row in list.get_children():
		out.append([(row.get_node("Name") as Label).text, (row.get_node("Amount") as Label).text])
	return out


func check_row(r: Dictionary, k: int, name: String, status: String, warn: bool) -> void:
	check(int(r["key"]) == k and r["name"] == name and r["status"] == status and bool(r["warn"]) == warn,
		"row %s: %s" % [name, str(r)])


func check(ok: bool, what: String) -> void:
	if not ok:
		failures += 1
		print("FAIL: " + what)
