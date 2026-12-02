extends SceneTree
## UI-LOAD: the Settings tab scrolls, headless (the tabbed page by itself, no world):
##   godot --headless --path game --script res://tests/settings_scroll_test.gd
## At a small window (the shell's canvas shrunk to fit, as main.gd does): the mouse wheel over
## the fields scrolls them to the end, where the last control and its note are inside the
## panel's view, and back to the top; dragging the scroll bar's grabber scrolls them; moving
## the focus down field by field with the arrow key scrolls each focused control into view.
## The wheel and drag checks run on the page as it is when its fields overflow, and again
## with a tall spacer fixture added at the top, so they run whatever the page's own height.
## Prints PASS/FAIL lines; exits 0 only if all passed.

const TabbedPage := preload("res://ui/tabbed_page/tabbed_page.tscn")
const WindowFit := preload("res://ui/window_fit.gd")
const SMALL := Vector2(960, 540)

var failures := 0


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func frames(n: int) -> void:
	for i in n:
		await process_frame


## `c`'s rectangle on the window.
func rect_of(c: Control) -> Rect2:
	var t := c.get_global_transform_with_canvas()
	return Rect2(t * Vector2.ZERO, t.basis_xform(c.size))


## Whether `inner` lies inside `outer`, to a pixel.
func inside(inner: Rect2, outer: Rect2) -> bool:
	return outer.grow(1.0).encloses(inner)


func mouse_button(at: Vector2, button: MouseButton, pressed: bool) -> void:
	var e := InputEventMouseButton.new()
	e.button_index = button
	e.pressed = pressed
	e.position = at
	e.global_position = at
	if button == MOUSE_BUTTON_LEFT and pressed:
		e.button_mask = MOUSE_BUTTON_MASK_LEFT
	root.push_input(e)


func wheel(at: Vector2, down: bool, times: int) -> void:
	for i in times:
		var b := MOUSE_BUTTON_WHEEL_DOWN if down else MOUSE_BUTTON_WHEEL_UP
		mouse_button(at, b, true)
		mouse_button(at, b, false)
		await process_frame


func drag(from: Vector2, to: Vector2) -> void:
	mouse_button(from, MOUSE_BUTTON_LEFT, true)
	await process_frame
	for i in range(1, 9):
		var e := InputEventMouseMotion.new()
		var at := from.lerp(to, i / 8.0)
		e.position = at
		e.global_position = at
		e.relative = (to - from) / 8.0
		e.button_mask = MOUSE_BUTTON_MASK_LEFT
		root.push_input(e)
		await process_frame
	mouse_button(to, MOUSE_BUTTON_LEFT, false)
	await process_frame


func key(k: Key) -> void:
	for pressed in [true, false]:
		var e := InputEventKey.new()
		e.keycode = k
		e.physical_keycode = k
		e.pressed = pressed
		root.push_input(e)
		await process_frame


func run() -> void:
	var canvas := Control.new()
	root.add_child(canvas)
	var page = TabbedPage.instantiate()
	canvas.add_child(page)
	await frames(2)
	var fit := WindowFit.apply(canvas, SMALL)
	page.show_tab("settings")
	await frames(4)
	check(fit < 1.0, "the canvas is shrunk for the small window (scale %.2f)" % fit)
	var settings: Control = page.settings
	var scroll: ScrollContainer = settings.scroll
	var bar := scroll.get_v_scroll_bar()
	var sun: Control = settings.get_node("%SunShadows")
	# The page ends with Fixed Camera.
	var last: Control = settings.get_node("%FixedCamera")
	var last_note: Control = last.get_parent().get_parent().get_node("Note/FixedCameraNote")
	var choices: Array[String] = []
	settings.sun_shadows_changed.connect(func(choice: String): choices.append(choice))
	sun.choose(1)
	sun.choose(0)
	check(choices == ["traced", "map"], "Sun shadows reports both choices")
	var vine: Control = settings.get_node("%VineFine")
	var detail: Array[bool] = []
	settings.vine_fine_changed.connect(func(enabled: bool): detail.append(enabled))
	vine.choose(0)
	vine.choose(1)
	check(detail == [false, true], "Vine detail reports both choices")
	var overflow := bar.max_value - bar.page
	print("window %s; fields %.0f px tall in a %.0f px view" % [root.size, bar.max_value, bar.page])
	if overflow > 0.0:
		await scroll_checks(settings, scroll, last, last_note, "the page as it is")
	else:
		print("NOTE the page's own fields fit at this size; the spacer case below checks the scroll")

	# The same with a spacer fixture below the first field, so the fields always overflow
	# (below it, not above: the first field must stay at the top, where opening focuses it).
	var spacer := Control.new()
	spacer.custom_minimum_size = Vector2(0, 1400)
	var form: Control = settings.get_node("%Form")
	form.add_child(spacer)
	form.move_child(spacer, 1)
	scroll.scroll_vertical = 0
	await frames(4)
	check(bar.max_value - bar.page > 0.0, "with the spacer the fields overflow")
	await scroll_checks(settings, scroll, last, last_note, "with a spacer")

	# Reopened after being left scrolled to the end, the page opens at the top.
	scroll.scroll_vertical = int(bar.max_value)
	await frames(2)
	page.show_tab("settings")
	await frames(3)
	check(scroll.scroll_vertical == 0, "reopened after scrolling to the end, it opens at the top (%d)" % scroll.scroll_vertical)
	spacer.queue_free()
	await frames(2)

	page.queue_free()
	canvas.queue_free()
	await frames(2)
	print("SETTINGS SCROLL TEST: %d failures" % failures)
	quit(0 if failures == 0 else 1)


func scroll_checks(settings: Control, scroll: ScrollContainer, last: Control, last_note: Control, case: String) -> void:
	var bar := scroll.get_v_scroll_bar()
	var view := rect_of(scroll)
	# Over the label column (labels take no mouse), so the wheel goes to the scroll itself.
	var over := Vector2(view.position.x + 20.0, view.get_center().y)
	var end := int(bar.max_value - bar.page)
	scroll.scroll_vertical = 0
	settings.focus_first()
	await frames(3)
	check(scroll.scroll_vertical == 0, "%s: starts at the top" % case)
	check(not inside(rect_of(last_note), view), "%s: the last note starts out of view" % case)

	# The wheel, over the fields, to the end and back.
	await wheel(over, true, 80)
	await frames(2)
	check(scroll.scroll_vertical >= end - 1, "%s: the wheel scrolls to the end (%d of %d)" % [case, scroll.scroll_vertical, end])
	check(inside(rect_of(last), rect_of(scroll)) and inside(rect_of(last_note), rect_of(scroll)),
		"%s: at the end the last control and its note are in view" % case)
	await wheel(over, false, 80)
	await frames(2)
	check(scroll.scroll_vertical == 0, "%s: the wheel scrolls back to the top (%d)" % [case, scroll.scroll_vertical])

	# The bar: shown, and dragging its grabber scrolls.
	check(bar.visible and bar.is_visible_in_tree(), "%s: the scroll bar shows" % case)
	var track := rect_of(bar)
	var grab_from := Vector2(track.get_center().x, track.position.y + 4.0)
	await drag(grab_from, Vector2(grab_from.x, track.end.y + 40.0))
	await frames(2)
	check(scroll.scroll_vertical >= end - 1, "%s: dragging the bar's grabber to the bottom scrolls to the end (%d of %d)" % [case, scroll.scroll_vertical, end])

	# Focus moving down field by field brings each focused control into view.
	scroll.scroll_vertical = 0
	settings.focus_first()
	await frames(3)
	var seen_all := true
	for i in 10:
		await key(KEY_DOWN)
		await frames(2)
		var f := root.gui_get_focus_owner()
		if f == null or not inside(rect_of(f), rect_of(scroll)):
			seen_all = false
	check(seen_all, "%s: each control the down arrow focuses is scrolled into view" % case)
	check(root.gui_get_focus_owner() == last, "%s: the down arrow reaches the last control: %s" % [case, root.gui_get_focus_owner()])
	check(inside(rect_of(last), rect_of(scroll)), "%s: the last control, focused, is in view" % case)
