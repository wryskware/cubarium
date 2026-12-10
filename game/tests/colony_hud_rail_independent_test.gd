extends SceneTree
## LIBGL_ALWAYS_SOFTWARE=1 timeout 270 godot --headless --path game --script res://tests/colony_hud_rail_independent_test.gd

const HudScene := preload("res://ui/colony/colony_hud.tscn")
const TopBarScene := preload("res://ui/top_bar.tscn")
const InspectScene := preload("res://ui/inspect_panel.tscn")
const Bindings := preload("res://ui/colony/colony_bindings.gd")
const COLONIST := 731
const ORDER := 64

var checks_failed := 0
var tests_passed := 0
var tests_failed := 0


class Session extends RefCounted:
	var snapshot := {"colonists": [], "designations": [], "orders": {"levels": 5, "normal": 3}}
	var edits: Array[Dictionary] = []
	var answers := {}
	var ticket := 0

	func query(name: String, _args) -> Variant:
		match name:
			"colony": return snapshot.duplicate(true)
			"summary": return {"voxel_m": 1.0, "width": 512, "depth": 512}
			"clock": return {"day": 4, "hour": 9.5}
			"jobs_at": return {"jobs": ["gather", "fell"]}
			"animal": return {"animal": {"label": "Colonist", "stage": "adult", "activity": "hauling"}}
		return {"error": "unexpected query " + name}

	func query_send(name: String, args) -> int:
		return answer(query(name, args))

	func edit_send(payload: Dictionary) -> int:
		edits.append(payload.duplicate(true))
		var edit: Dictionary = payload["colony"]
		if edit["op"] == "priority":
			for target in snapshot.designations:
				if target.id == edit.id:
					target.priority = edit.dots
		return answer({"ok": true})

	func answer(reply: Variant) -> int:
		ticket += 1
		answers[ticket] = reply
		return ticket

	func take_reply(id: int) -> Dictionary:
		var reply: Variant = answers[id]
		answers.erase(id)
		return {"state": "ready", "reply": reply}

	func status() -> Dictionary:
		return {"running": true, "tick": 200, "paused": false, "speed": 1.0}


class View extends Node:
	signal clicked(id: int)

	var free_camera := false
	var tool
	var orders := {}
	var animals := {}

	func free_pick() -> Dictionary:
		return {"cell": [8, 9, 10], "face": 1}

	func world_screen(p: Vector3) -> Vector2:
		return orders.get(int(p.x), Vector2(-1, -1))

	func animal_screen(id: int) -> Vector2:
		return animals.get(id, Vector2(-1, -1))

	func set_free_camera(on: bool) -> void:
		free_camera = on

	func set_highlight(_id: int) -> void:
		pass

	var following := -1

	func follow(id: int) -> void:
		following = id

	func stop_follow() -> void:
		following = -1


class Shell extends "res://main.gd":
	# Exercise the real shell handlers with a clear world and no startup screens.
	func overlay_open() -> bool:
		return false


class Fixture extends RefCounted:
	var viewport := SubViewport.new()
	var shell := Shell.new()
	var session := Session.new()
	var view := View.new()
	var hud = HudScene.instantiate()
	## TOP-BAR: the shell's top bar, the clock frame the rail sits under.
	var bar = TopBarScene.instantiate()


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	for test: Callable in [test_rail_scroll, test_slide_and_picks, test_escape_order, test_marks,
			test_frames, test_inspect_mode, test_tool_rows, test_page_shortcut, test_priority]:
		var before := checks_failed
		await test.call()
		if checks_failed == before:
			tests_passed += 1
			print("PASS ", test.get_method())
		else:
			tests_failed += 1
			print("FAIL ", test.get_method())
	print("HUD rail independent: %d passed, %d failed (%d failed checks)" %
		[tests_passed, tests_failed, checks_failed])
	quit(1 if tests_failed else 0)


func check(ok: bool, message: String) -> void:
	if not ok:
		checks_failed += 1
		print("  ", message)


func setup(count := 3, canvas := Vector2i(1920, 1080)) -> Fixture:
	var f := Fixture.new()
	f.viewport.size = canvas
	root.add_child(f.viewport)
	var frame := Control.new()
	Shell.WindowFit.apply(frame, canvas)
	frame.mouse_filter = Control.MOUSE_FILTER_IGNORE
	f.viewport.add_child(f.view)
	f.viewport.add_child(frame)
	frame.add_child(f.hud)
	frame.add_child(f.bar)
	# Advance HUD frames explicitly so input, layout and animation samples have fixed ordering.
	f.hud.set_process(false)
	for i in count:
		f.session.snapshot.colonists.append({"id": COLONIST + i, "job": "haul" if i % 2 == 0 else "fell",
			"phase": "working", "hunger": 0.4, "rest": 0.8, "fear": 0.2, "at": [0, 0, 0]})
	f.shell.ui = frame
	f.shell.session = f.session
	f.shell.world_view = f.view
	f.view.clicked.connect(f.shell._on_clicked)
	f.shell.colony = f.hud
	f.shell.notices = Control.new()
	frame.add_child(f.shell.notices)
	f.shell.inspect = InspectScene.instantiate()
	f.shell.inspect.shell = f.shell
	frame.add_child(f.shell.inspect)
	f.hud.avoid(f.shell.inspect)
	f.hud.setup(f.session, f.view)
	f.bar.setup(f.session)
	f.bar.visible = true
	f.hud.set_top_bar(f.bar)
	f.shell.top_bar = f.bar
	f.shell.colony_seen = true
	f.shell._sync_colony_mode()
	f.hud.refresh()
	f.shell._place_inspect()
	await layout_frame()
	return f


func cleanup(f: Fixture) -> void:
	f.viewport.free()
	f.shell.free()


func layout_frame() -> void:
	await process_frame
	await process_frame


func mouse_button(at: Vector2, pressed: bool, button := MOUSE_BUTTON_LEFT) -> InputEventMouseButton:
	var event := InputEventMouseButton.new()
	event.position = at
	event.button_index = button
	event.pressed = pressed
	return event


func click(f: Fixture, at: Vector2) -> void:
	f.viewport.push_input(mouse_button(at, true), true)
	f.viewport.push_input(mouse_button(at, false), true)


func key(hud, action: String) -> bool:
	var event := InputEventKey.new()
	event.physical_keycode = Bindings.KEYS[action][0]
	event.pressed = true
	return hud.tool_key(event)


func row(hud, id: int) -> BaseButton:
	return hud.rail_rows.get_node_or_null("Colonist_%d" % id)


func order(id := ORDER) -> Dictionary:
	return {"id": id, "kind": "gather", "status": "open", "priority": 3, "cells": 1, "at": [id, 0, 0]}


func hover(f: Fixture, at: Vector2) -> void:
	var event := InputEventMouseMotion.new()
	event.position = at
	f.hud.tool_input(event)
	f.hud._process(0.0)


func screen(f: Fixture) -> Rect2:
	return Rect2(Vector2.ZERO, f.viewport.size)


func test_rail_scroll() -> void:
	var f := await setup(36, Vector2i(1280, 720))
	var hud = f.hud
	var colonists: Array = f.session.snapshot.colonists
	# Every colonist has a visible mark to locate within the scrolling viewport.
	for c in colonists:
		c["refused"] = [{"designation": ORDER, "why": "too_far", "by": c.id}]
	hud.refresh()
	await layout_frame()

	var scroll: ScrollContainer = hud.rail_rows.get_parent()
	var clip: Control = scroll.get_parent().get_parent()
	var rail_bounds: Rect2 = hud.rail.get_global_rect()
	check(hud.rail.visible and screen(f).encloses(footprint(hud.rail)), "rest rail fits on screen")
	check(hud.rail_rows.get_child_count() == colonists.size(), "rest rail has all %d rows, got %d" %
		[colonists.size(), hud.rail_rows.get_child_count()])
	check(hud.rail_rows.size.y > scroll.size.y, "the roster overflows its scroll area")
	var visible_area := scroll.get_global_rect().intersection(clip.get_global_rect())
	var contents := {}
	for c in colonists:
		var item := row(hud, c.id)
		if item == null:
			check(false, "missing rail row for %d" % c.id)
			continue
		var id_label: Label = item.get_node("Content/Id")
		var job_label: Label = item.get_node("Content/Doing")
		var mark: NeonMark = item.get_node("Content/Mark")
		check(id_label.text.strip_edges() == str(c.id) and job_label.text == c.job and mark.kind != NeonMark.Kind.NONE,
			"rail row %d shows its id, job and mark" % c.id)
		contents[c.id] = [id_label, job_label, mark]

	var wheel := mouse_button(visible_area.get_center(), true, MOUSE_BUTTON_WHEEL_DOWN)
	var fully_visible := func(part: Control) -> bool:
		return part.is_visible_in_tree() and visible_area.encloses(part.get_global_rect())
	for step in 32:
		for id in contents.keys():
			if contents[id].all(fully_visible):
				contents.erase(id)
		var before := scroll.scroll_vertical
		f.viewport.push_input(wheel, true)
		await process_frame
		if contents.is_empty() or scroll.scroll_vertical == before:
			break
	check(scroll.scroll_vertical > 0 and hud.rail.get_global_rect() == rail_bounds,
		"the wheel scrolls the roster within the stationary rail")
	check(contents.is_empty(), "these rail rows are never fully exposed by scrolling: %s" % [contents.keys()])
	cleanup(f)


func check_slide(hud, from: float, to: float, action: String) -> void:
	var previous := from
	var between := false
	var monotonic := true
	var step: float = hud.RAIL_SLIDE_S / 6.0
	for i in 8:
		hud._process(step)
		var width: float = hud.rail.size.x
		between = between or (width > minf(from, to) and width < maxf(from, to))
		monotonic = monotonic and (width >= previous if to > from else width <= previous)
		previous = width
	check(between and monotonic and is_equal_approx(previous, to),
		"%s slides monotonically from %s to %s (intermediate %s, monotonic %s, end %s)" %
		[action, from, to, between, monotonic, previous])


func check_selection(hud, id: int, source: String) -> void:
	var selected: Array[String] = []
	for item: BaseButton in hud.rail_rows.get_children():
		if item.button_pressed:
			selected.append(item.get_node("Content/Id").text)
	check(hud.picked == id and selected == ([str(id)] if id >= 0 else []),
		"%s selects only the expected id %d (got %s)" % [source, id, selected])


func test_slide_and_picks() -> void:
	var f := await setup()
	var hud = f.hud
	var rest: float = hud.rail.size.x
	# Reference widths come from the two settled states. Exercise the animation separately.
	hud.pick_colonist(COLONIST)
	hud.settle()
	var table: float = hud.rail.size.x
	hud.pick_colonist(-1)
	hud.settle()
	await layout_frame()
	check(table > rest, "table is wider than the rail")

	click(f, row(hud, COLONIST).get_global_rect().get_center())
	check_slide(hud, rest, table, "rail row click")
	check_selection(hud, COLONIST, "rail row click")
	check(row(hud, COLONIST).get_node("Content/Hunger").is_visible_in_tree(), "full table shows needs")
	await layout_frame()
	click(f, row(hud, COLONIST).get_global_rect().get_center())
	check_slide(hud, table, rest, "repeat row click")
	check_selection(hud, -1, "repeat row click")

	var taken := order()
	taken["by"] = COLONIST + 1
	taken["status"] = "claimed"
	f.session.snapshot.designations = [taken]
	hud.refresh()
	hud.set_log_open(true)
	await layout_frame()
	var taken_row: BaseButton
	for item: BaseButton in hud.log_rows.get_children():
		if item.get_meta("entry").get("colonist") == COLONIST + 1:
			taken_row = item
	check(taken_row != null, "taking an order produces a clickable colonist log line")
	if taken_row != null:
		click(f, taken_row.get_global_rect().get_center())
		check_slide(hud, rest, table, "colonist log click")
		check_selection(hud, COLONIST + 1, "colonist log click")
	hud.pick_colonist(-1)
	hud.settle()
	f.view.clicked.emit(COLONIST + 2)
	check_slide(hud, rest, table, "world pick through the shell")
	check_selection(hud, COLONIST + 2, "world pick through the shell")
	hud.set_log_open(false)
	check(hud.escape(), "Esc consumes the table close")
	check_slide(hud, table, rest, "Esc")
	check_selection(hud, -1, "Esc")
	cleanup(f)


func test_escape_order() -> void:
	var f := await setup()
	var hud = f.hud
	var at := screen(f).get_center()
	f.view.orders[ORDER] = at
	f.session.snapshot.designations = [order()]
	hud.refresh()
	hud.pick_colonist(COLONIST)
	hud.settle()
	hud.set_log_open(true)
	hover(f, at)
	hud.tool_input(mouse_button(at, true))
	hud.tool_input(mouse_button(at, false))
	hover(f, at * 0.5)
	key(hud, "arm")
	hud.tool_input(mouse_button(at, true))
	check(hud.ring.visible and hud.brush_button.button_pressed and hud.pinned == ORDER
		and hud.log_box.visible and hud.table_open(), "all five Esc layers start open")

	check(hud.escape() and not hud.ring.visible and hud.brush_button.button_pressed and hud.pinned == ORDER
		and hud.log_box.visible and hud.picked == COLONIST, "first Esc closes only the ring")
	check(hud.escape() and not hud.brush_button.button_pressed and hud.pinned == ORDER
		and hud.log_box.visible and hud.picked == COLONIST, "second Esc disarms only the brush")
	check(hud.escape() and hud.pinned == -1 and hud.log_box.visible and hud.picked == COLONIST,
		"Esc unpins the card ahead of the log and table")
	check(hud.escape() and not hud.log_box.visible and hud.log_line.visible and hud.picked == COLONIST,
		"Esc closes the log ahead of the table")
	check(hud.escape() and hud.picked == -1 and not hud.escape(), "Esc folds the table and then has nothing to close")
	cleanup(f)


func order_mark(hud, id: int) -> NeonMark:
	return hud.marks.get_node("Mark_d%d/Glyph" % id)


func check_mark(mark: NeonMark, kind: NeonMark.Kind, palette: StringName, what: String) -> void:
	check(mark.kind == kind, "%s glyph is %s, expected %s" %
		[what, NeonMark.Kind.keys()[mark.kind], NeonMark.Kind.keys()[kind]])
	check(mark.colour().is_equal_approx(mark.get_theme_color(palette, &"NeonMark")),
		"%s uses theme %s (got %s)" % [what, palette, mark.colour()])


func test_marks() -> void:
	var f := await setup()
	var hud = f.hud
	var refusal := [{"designation": ORDER, "why": "too_far", "by": COLONIST}]
	f.session.snapshot.colonists[0]["refused"] = refusal
	f.session.snapshot.colonists[1]["blocked"] = "no_route"
	var refused := order()
	refused["refused"] = refusal
	var blocked := order(ORDER + 1)
	blocked["blocked"] = "no_route"
	f.session.snapshot.designations = [refused, blocked, order(ORDER + 2)]
	for i in 3:
		f.view.orders[ORDER + i] = Vector2(f.viewport.size) * Vector2(0.35 + i * 0.12, 0.45)
	hud.refresh()
	hud._process(0.0)
	check_mark(row(hud, COLONIST).get_node("Content/Mark"), NeonMark.Kind.REFUSED, &"bad", "refused colonist")
	check_mark(row(hud, COLONIST + 1).get_node("Content/Mark"), NeonMark.Kind.STUCK, &"bad", "blocked colonist")
	check_mark(order_mark(hud, ORDER), NeonMark.Kind.REFUSED, &"bad", "refused order")
	check_mark(order_mark(hud, ORDER + 1), NeonMark.Kind.REFUSED, &"bad", "blocked order")
	check_mark(order_mark(hud, ORDER + 2), NeonMark.Kind.PENDING, &"pending", "pending order")
	hud.pick_colonist(COLONIST)
	hud.settle()
	check_mark(row(hud, COLONIST).get_node("Content/Mark"), NeonMark.Kind.REFUSED, &"bad", "selected refused colonist")
	hover(f, f.view.orders[ORDER])
	hud._process(0.0)
	check(order_mark(hud, ORDER).colour().is_equal_approx(Color.WHITE), "hovered refused order is white")
	check_mark(order_mark(hud, ORDER + 2), NeonMark.Kind.PENDING, &"pending", "other order stays amber")
	hover(f, Vector2(-1, -1))
	hud._process(0.0)
	check_mark(order_mark(hud, ORDER), NeonMark.Kind.REFUSED, &"bad", "refused order after hover")
	cleanup(f)


func footprint(panel: PanelContainer) -> Rect2:
	var rect := panel.get_global_rect()
	var skin := panel.get_theme_stylebox("panel")
	if skin is StyleBoxNeonBrackets:
		return panel.get_global_transform() * skin._get_draw_rect(Rect2(Vector2.ZERO, panel.size))
	return rect


func check_frames(f: Fixture, panels: Array, state: String) -> void:
	var canvas := screen(f)
	for i in panels.size():
		var panel: PanelContainer = panels[i]
		var bounds := footprint(panel)
		check(panel.is_visible_in_tree() and canvas.encloses(bounds),
			"%s %s: %s visible and on screen (bounds %s)" % [canvas.size, state, panel.name, bounds])
		for j in range(i):
			var other: PanelContainer = panels[j]
			check(not bounds.intersects(footprint(other)), "%s %s: %s %s overlaps %s %s" %
				[canvas.size, state, panel.name, bounds, other.name, footprint(other)])


func test_frames() -> void:
	for canvas in [Vector2i(1920, 1080), Vector2i(1280, 720)]:
		var f := await setup(14, canvas)
		var hud = f.hud
		var inspect: PanelContainer = f.shell.inspect
		inspect.open(COLONIST)
		f.shell._place_inspect()
		f.session.snapshot.designations = [order()]
		hud.refresh()
		for expanded in [false, true]:
			hud.pick_colonist(COLONIST if expanded else -1)
			hud.set_log_open(expanded)
			hud.settle()
			await layout_frame()
			# Put the order in the world just outside a frame, where it can be hovered.
			for neighbor: PanelContainer in [hud.rail, hud.clock]:
				var edge := footprint(neighbor)
				var mark := order_mark(hud, ORDER)
				var mark_width := mark.get_global_transform().get_scale().x * mark.box_size
				var at := Vector2(edge.position.x - mark_width, edge.get_center().y)
				f.view.orders[ORDER] = at
				hover(f, at)
				await layout_frame()
				var mode := "table/open log" if expanded else "rail/folded log"
				check_frames(f, [hud.tools, hud.clock, hud.rail, hud.log_box if expanded else hud.log_line,
					inspect, hud.card, hud.tip], "%s beside %s" % [mode, neighbor.name])
				hover(f, Vector2(-1, -1)) # Reopen the card at the next mark position.
		cleanup(f)


func test_inspect_mode() -> void:
	var f := await setup()
	var inspect: PanelContainer = f.shell.inspect
	inspect.open(COLONIST)
	f.shell.colony_seen = false
	f.shell._sync_colony_mode()
	f.shell._place_inspect()
	var ordinary := inspect.get_theme_stylebox("panel")
	var rule: Control = inspect.get_node("Margin/Stack/Rule")
	check(not ordinary is StyleBoxNeonBrackets and rule.visible, "ordinary inspector has its usual panel and rule")
	for entering in [true, false]:
		f.shell.colony_seen = entering
		f.shell._sync_colony_mode()
		f.shell._place_inspect()
		var style := inspect.get_theme_stylebox("panel")
		check((style is StyleBoxNeonBrackets and not rule.visible) if entering else
			(style == ordinary and rule.visible), "inspector skin and rule follow colony mode %s" % entering)
	cleanup(f)


func test_tool_rows() -> void:
	# PLAN-VIEW moved Hunter's rack and Latrine into the plan view's Build tab (design/colony.md, "Jobs and orders":
	# "all building i think should be from the cyber menu. same with like placing beacons."), so
	# the HUD's rows are Brush, Plan view, Build and Beacon; the last three open the plan view.
	var f := await setup()
	var hud = f.hud
	var list: Node = hud.tools.get_node("Margin/List")
	check(not list.has_node("Rack") and not list.has_node("Latrine"), "building rows are not in the HUD")
	var rows := {"arm": hud.brush_button, "plan_view": list.get_node("PlanView"),
		"build": list.get_node("Build"), "beacon": list.get_node("Beacon")}
	for action in rows:
		var keycap: Label = rows[action].get_node("Content/Keycap")
		var bound: int = Bindings.KEYS[action][0]
		check(rows[action].is_visible_in_tree() and keycap.is_visible_in_tree()
			and keycap.text.strip_edges() == OS.get_keycode_string(bound), "%s shows with its bound key" % action)
	click(f, hud.brush_button.get_global_rect().get_center())
	check(hud.brush.armed and hud.brush_button.button_pressed and not hud.plan_open(), "clicking Brush arms and selects it")
	# Each plan row, by key and by click, opens the plan view on its tab and lets the brush go.
	var tab_of := {"plan_view": "", "build": "build", "beacon": "beacons"}
	for action in tab_of:
		for by_key in [true, false]:
			hud.set_plan_open(false)
			click(f, hud.brush_button.get_global_rect().get_center())
			if not hud.brush.armed:
				click(f, hud.brush_button.get_global_rect().get_center())
			if by_key:
				key(hud, action)
			else:
				click(f, rows[action].get_global_rect().get_center())
			var how := "key" if by_key else "click"
			check(hud.plan_open() and not hud.brush.armed, "%s by %s opens the plan view and disarms the brush" % [action, how])
			if tab_of[action] != "":
				check(hud.plan.tab == tab_of[action], "%s by %s opens the %s tab" % [action, how, tab_of[action]])
			check(not hud.tools.is_visible_in_tree(), "%s by %s: the HUD's tools give way to the plan view's frames" % [action, how])
	hud.set_plan_open(false)
	check(not hud.plan_open() and hud.tools.is_visible_in_tree(), "leaving brings the HUD's tools back")
	check(f.session.edits.is_empty(), "opening and leaving the plan view places nothing")
	cleanup(f)


func test_page_shortcut() -> void:
	var f := await setup()
	var hud = f.hud
	var title: Control = hud.rail.get_node("Margin/Clip/Table/Title")
	var hint: Label = title.get_node("PageHint")
	check(not hint.is_visible_in_tree(), "page hint is hidden before connection")
	var ids: Array[int] = []
	var receive := func(id: int): ids.append(id)
	hud.colonists_page_requested.connect(receive)
	hud.refresh()
	await layout_frame()
	check(hint.is_visible_in_tree(), "page hint appears with a connected receiver")
	var clip: Control = title.get_parent().get_parent()
	check(clip.get_global_rect().encloses(hint.get_global_rect()),
		"connected page hint fits in the rest rail (hint %s, clip %s)" %
		[hint.get_global_rect(), clip.get_global_rect()])
	click(f, hint.get_global_rect().get_center())
	hud.pick_colonist(COLONIST + 1)
	hud.settle()
	await layout_frame()
	click(f, hint.get_global_rect().get_center())
	check(ids == [-1, COLONIST + 1], "page shortcut emits [-1, %d], got %s" % [COLONIST + 1, ids])
	hud.colonists_page_requested.disconnect(receive)
	hud.refresh()
	check(not hint.is_visible_in_tree(), "page hint hides after the receiver disconnects")
	cleanup(f)


func test_priority() -> void:
	var f := await setup()
	var hud = f.hud
	var at := screen(f).get_center()
	f.view.orders[ORDER] = at
	f.session.snapshot.designations = [order()]
	hud.refresh()
	hover(f, at)
	hud.tool_input(mouse_button(at, true))
	hud.tool_input(mouse_button(at, false))
	await layout_frame()
	var dots: NeonPriorityDots = hud.card_dots
	check(dots.is_visible_in_tree() and dots.index == 2, "order card starts at fixture priority 3")
	var first_dot := dots.global_position + Vector2(dots.dot_size * 0.5, dots.size.y * 0.5)
	click(f, first_dot)
	hud._process(0.0)
	check(f.session.edits == [{"colony": {"op": "priority", "id": ORDER, "dots": 1}}],
		"one dot click sends exactly one edit for this order and dot (got %s)" % [f.session.edits])
	check(hud.reply.designations[0].priority == 1 and dots.index == 0, "the reply changes the order and its lit dots")
	click(f, first_dot)
	hud._process(0.0)
	check(f.session.edits.size() == 1, "clicking the active dot produces no second edit")
	cleanup(f)
