extends SceneTree
## APP-UI-FRAME-TESTS (independent): the neon controls, their caches and the panels still show
## what changed now that they redo their work only on change. Headless, no renderer:
##   godot --headless --path game --script res://tests/ui_frame_stale_panels_indep_test.gd
##
##   - NeonMark, NeonPriorityDots and NeonDotProgress redraw when a value changes;
##   - the shaped-text cache answers as a fresh shaping does for every font, size and text,
##     including text seen before; what it hands out can be changed without changing what it
##     hands out next; it stays bounded over many texts, and an evicted text comes back right;
##   - the panel-fill picture cache stays bounded over many sizes, an evicted size comes back
##     the same picture, and a new colour makes a new picture;
##   - the save slots' buttons follow busy and has_world the next frame, and a new save's row
##     is there after a refresh;
##   - the new-world picker shows on its first frame shown what its candidates did while it
##     was hidden;
##   - the map editor's Checks page shows a run's progress, its stage and its cancel the frame
##     after each lands;
##   - the inspect panel shows a life event added to the record, also when the very same
##     record object was changed in place, and "no events" when the record goes;
##   - the shell's inspect panel sits in its colony frame after leaving and entering colony
##     mode and after a resize.

const MapFake := preload("res://tests/map_session_fake.gd")
const WindowFit := preload("res://ui/window_fit.gd")

var failures := 0


func _initialize() -> void:
	run()


func run() -> void:
	await test_neon_controls()
	test_shape_cache()
	test_bands_cache()
	await test_save_slots()
	await test_new_world()
	await test_map_checks()
	await test_inspect_life()
	test_place_inspect()
	if failures == 0:
		print("ui_frame_stale_panels_indep_test: all passed")
	else:
		print("ui_frame_stale_panels_indep_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


func check(ok: bool, what: String) -> void:
	print(("  PASS " if ok else "  FAIL ") + what)
	if not ok:
		failures += 1


func frames(n: int) -> void:
	for i in n:
		await process_frame


# --- neon controls ---------------------------------------------------------------------------

class Draws:
	extends RefCounted
	var n := 0
	func hit() -> void:
		n += 1


## How many times `c` drew over the frame after `change` ran.
func redraws(c: Control, d: Draws, change: Callable) -> int:
	await frames(1)
	var before := d.n
	change.call()
	await frames(1)
	return d.n - before


func watch(c: Control) -> Draws:
	var d := Draws.new()
	c.size = Vector2(120, 40)
	root.add_child(c)
	c.draw.connect(d.hit)
	return d


func test_neon_controls() -> void:
	var mark := NeonMark.new()
	var dm := watch(mark)
	await frames(2)
	check(await redraws(mark, dm, func(): mark.kind = NeonMark.Kind.PENDING) >= 1, "NeonMark: a new kind redraws")
	check(await redraws(mark, dm, func(): mark.highlighted = true) >= 1, "NeonMark: highlighted redraws")
	check(await redraws(mark, dm, func(): mark.highlighted = false) >= 1, "NeonMark: highlight off redraws")
	check(await redraws(mark, dm, func(): mark.kind = NeonMark.Kind.REFUSED) >= 1, "NeonMark: the old kind back redraws")

	var dots := NeonPriorityDots.new()
	var dd := watch(dots)
	await frames(2)
	dots.levels = 5
	dots.index = 2
	check(await redraws(dots, dd, func(): dots.index = 4) >= 1 and dots.index == 4, "NeonPriorityDots: a new index redraws")
	var narrow := dots.get_combined_minimum_size().x
	check(await redraws(dots, dd, func(): dots.levels = 7) >= 1 and dots.get_combined_minimum_size().x > narrow,
		"NeonPriorityDots: more levels redraw and widen it")
	check(await redraws(dots, dd, func(): dots.index = 0) >= 1 and dots.index == 0, "NeonPriorityDots: back to one dot redraws")

	var bar := NeonDotProgress.new()
	var db := watch(bar)
	await frames(2)
	bar.value = 0.5
	check(await redraws(bar, db, func(): bar.value = 0.25) >= 1 and is_equal_approx(bar.value, 0.25), "NeonDotProgress: a new value redraws")
	check(await redraws(bar, db, func(): bar.value = 2.0) >= 1 and bar.value == 1.0, "NeonDotProgress: past the end it redraws full")
	check(await redraws(bar, db, func(): bar.indeterminate = true) >= 1, "NeonDotProgress: indeterminate on redraws")
	check(await redraws(bar, db, func(): bar.indeterminate = false) >= 1, "NeonDotProgress: indeterminate off redraws")
	for c in [mark, dots, bar]:
		c.queue_free()
	await process_frame


# --- the shaped-text cache ------------------------------------------------------------------

func test_shape_cache() -> void:
	var chrome: Font = load("res://ui/neon/fonts/chrome.tres")
	var title: Font = load("res://ui/neon/fonts/title.tres")
	var text := "Cache 0451 test"
	# The reference is a fresh shaping (what every draw did before the cache).
	var fresh: Array = NeonDotField._shape(chrome, 26, text)
	check(fresh.size() == text.length(), "shaping: one glyph per character (%d for %d)" % [fresh.size(), text.length()])
	var got: Array = NeonDotField._glyphs(chrome, 26, text)
	check(got == fresh, "shape cache: first answer as a fresh shaping")
	# A caller marks glyphs clipped and moves pens (as a label's draw does), and drops one.
	for g in got:
		g.index = -1
		g.rid = RID()
		g["pen"] = Vector2(5, 5)
		g.advance = 0.0
	got.pop_back()
	check(NeonDotField._glyphs(chrome, 26, text) == fresh, "shape cache: what a caller changed does not reach the next answer")
	# Size and font are part of the answer.
	var big: Array = NeonDotField._glyphs(chrome, 40, text)
	check(big == NeonDotField._shape(chrome, 40, text) and big[0].advance > fresh[0].advance,
		"shape cache: another size gets its own shaping (advance %.1f at 40 vs %.1f at 26)" % [big[0].advance, fresh[0].advance])
	var other: Array = NeonDotField._glyphs(title, 26, text)
	check(other == NeonDotField._shape(title, 26, text) and other != fresh,
		"shape cache: another font gets its own shaping")
	check(NeonDotField._glyphs(chrome, 26, text) == fresh, "shape cache: text seen before, back in the first font and size, is right")
	# Many distinct texts: bounded, and the first (long since evicted) comes back right.
	var cap: int = NeonDotField.SHAPE_CACHE_MAX
	for i in cap + 64:
		NeonDotField._glyphs(chrome, 26, "line %d" % i)
	check(NeonDotField._shape_cache.size() <= cap, "shape cache: bounded after %d texts (%d kept, at most %d)" % [cap + 64, NeonDotField._shape_cache.size(), cap])
	check(NeonDotField._glyphs(chrome, 26, "line 0") == NeonDotField._shape(chrome, 26, "line 0"),
		"shape cache: an evicted text asked again is shaped right")
	for i in 40:
		NeonDotField._glyphs(chrome, 8 + i, text)
	check(NeonDotField._shape_cache.size() <= cap, "shape cache: bounded over 40 sizes too (%d)" % NeonDotField._shape_cache.size())


# --- the panel fill's pictures ---------------------------------------------------------------

func picture(b: StyleBoxNeonBands, px: Vector2i) -> PackedByteArray:
	return b._texture(px).get_image().get_data()


func test_bands_cache() -> void:
	var b := StyleBoxNeonBands.new()
	var first := Vector2i(40, 90)
	var want := picture(StyleBoxNeonBands.new(), first)
	check(picture(b, first) == want, "bands: a picture as a fresh box draws it")
	var cap: int = StyleBoxNeonBands.CACHE_MAX
	for i in cap * 3:
		b._texture(Vector2i(41 + i, 90))
	check(b._cache.size() <= cap, "bands: bounded after %d sizes (%d kept, at most %d)" % [cap * 3, b._cache.size(), cap])
	check(picture(b, first) == want, "bands: an evicted size comes back the same picture")
	var shown := picture(b, first)
	b.colors = PackedColorArray([Color.RED, Color.GREEN, Color.BLUE, Color.WHITE, Color.BLACK])
	var fresh := StyleBoxNeonBands.new()
	fresh.colors = b.colors
	check(picture(b, first) != shown and picture(b, first) == picture(fresh, first), "bands: new colours make a new picture")


# --- save slots ------------------------------------------------------------------------------

class FakeSaves:
	extends RefCounted
	var slots: Array = []
	func list(_session) -> Array:
		return slots.duplicate(true)
	func exists(n: String) -> bool:
		return slots.any(func(s): return s["name"] == n)
	func next_name() -> String:
		return "World 9"
	func is_autosave(n: String) -> bool:
		return n.ends_with("autosave")


class SlotShell:
	extends RefCounted
	var saves := FakeSaves.new()
	var session = null
	var busy_now := ""
	var world := true
	func busy() -> String:
		return busy_now
	func has_world() -> bool:
		return world
	func species_label(n: String) -> String:
		return n


func slot_button(p: Control, action: String, slot: String) -> BaseButton:
	for b in p.find_children("*", "BaseButton", true, false):
		if b.has_meta("slot_action") and b.get_meta("slot_action") == action + ":" + slot:
			return b
	return null


func test_save_slots() -> void:
	var sh := SlotShell.new()
	for n in ["World 1", "World 2"]:
		sh.saves.slots.append({"name": n, "loadable": true, "meta": null, "thumb": ""})
	var p = load("res://ui/save_slots.tscn").instantiate()
	p.shell = sh
	root.add_child(p)
	await process_frame
	p.open("save")
	await process_frame
	var load_b := slot_button(p, "load", "World 1")
	var over_b := slot_button(p, "overwrite", "World 1")
	var del_b := slot_button(p, "delete", "World 2")
	check(load_b != null and not load_b.disabled and not over_b.disabled and not del_b.disabled, "slots: open, idle, a world running: every button live")
	sh.busy_now = "saving"
	await process_frame
	check(load_b.disabled and over_b.disabled and del_b.disabled, "slots: busy, the next frame every button is off")
	sh.busy_now = ""
	await process_frame
	check(not load_b.disabled and not over_b.disabled and not del_b.disabled, "slots: idle again, the next frame they are live")
	sh.world = false
	await process_frame
	check(over_b.disabled and not load_b.disabled, "slots: the world gone, the next frame Overwrite is off and Load is not")
	sh.world = true
	await process_frame
	check(not over_b.disabled, "slots: a world again, the next frame Overwrite is live")
	# A save made: the shell refreshes the page; its row is there and live the next frame.
	sh.saves.slots.append({"name": "World 3", "loadable": true, "meta": null, "thumb": ""})
	p.refresh()
	await process_frame
	var new_b := slot_button(p, "overwrite", "World 3")
	check(new_b != null and not new_b.disabled, "slots: a new save's row is shown and live")
	sh.saves.slots = sh.saves.slots.filter(func(s): return s["name"] != "World 2")
	p.refresh()
	await process_frame
	check(slot_button(p, "delete", "World 2") == null, "slots: a deleted save's row is gone")
	p.queue_free()
	await process_frame


# --- the new-world picker --------------------------------------------------------------------

class PickerSession:
	extends RefCounted
	var real = ClassDB.instantiate("CubariumSession")
	var list: Array = []
	func query(name, args):
		return real.query(name, args)
	func map_list(path):
		return real.map_list(path)
	func candidates():
		return list.duplicate(true)
	func status():
		return real.status()
	func founding():
		return real.founding()
	func cancel():
		pass
	func generate_candidates(_spec, _count):
		return ""


class PickerShell:
	extends RefCounted
	var session := PickerSession.new()
	func founding_estimate_s(_key):
		return 0.0
	func record_founding_s(_key, _elapsed):
		pass
	func found_candidate(_i, _dir := "", _spec := {}):
		return ""


func test_new_world() -> void:
	if not ClassDB.class_exists("CubariumSession"):
		print("  SKIP new world (no CubariumSession extension)")
		return
	var sh := PickerShell.new()
	var p = load("res://ui/new_world.tscn").instantiate()
	p.shell = sh
	root.add_child(p)
	p.setup()
	p.visible = true
	var refused: String = p.generate(2)
	check(refused == "" and p._cards.size() == 2, "picker: two terrains asked for (%s)" % refused)
	sh.session.list = [{"index": 0, "state": "generating"}, {"index": 1, "state": "generating"}]
	await frames(2)
	check(p._cards[0]["state"].text == "Drawing", "picker: a terrain being drawn says so (%s)" % p._cards[0]["state"].text)
	# Hidden (another page over it): one fails and one is cancelled meanwhile.
	p.visible = false
	sh.session.list = [{"index": 0, "state": "failed", "error": "no ground here"}, {"index": 1, "state": "cancelled"}]
	await frames(2)
	p.visible = true
	await process_frame
	check(p._cards[0]["state"].text == "No terrain" and p._cards[0]["summary"].text == "no ground here",
		"picker: shown again, the first frame shows the failure that came while hidden (%s / %s)" % [p._cards[0]["state"].text, p._cards[0]["summary"].text])
	check(p._cards[1]["state"].text == "Cancelled", "picker: and the cancelled one (%s)" % p._cards[1]["state"].text)
	p._clear_cards()
	p.queue_free()
	await process_frame


# --- the map editor's Checks page ------------------------------------------------------------

class MapViewDouble:
	extends RefCounted
	var frame_generation := 0
	var lighting_ready := true
	func free_pick() -> Dictionary:
		return {}
	func set_focus(_p: Vector3) -> void:
		pass
	func set_free_camera(_on: bool) -> void:
		pass
	func reset_framing() -> void:
		pass


func test_map_checks() -> void:
	var backend = MapFake.new()
	var editor = load("res://ui/map_editor.tscn").instantiate()
	root.add_child(editor)
	editor.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	editor.maps_root = OS.get_user_data_dir().path_join("ui-frame-stale-test-maps")
	editor.setup(backend, MapViewDouble.new())
	editor.open()
	editor.size_choice.index = 0
	editor.blank_button.pressed.emit()
	backend.complete()
	await frames(2)
	editor.show_tab("Checks")
	await frames(2)
	check(not editor.checks_run_button.disabled and editor.checks_cancel_button.disabled and not editor.checks_progress.visible,
		"checks: a map open and nothing running: Run live, Cancel off, no progress")
	editor.checks_run_button.pressed.emit()
	await process_frame
	check(editor.checks_progress.visible and not editor.checks_cancel_button.disabled and editor.checks_label.text.contains("Walk route"),
		"checks: the run started shows the next frame (%s)" % editor.checks_label.text)
	backend.advance(0.3)
	await process_frame
	check(is_equal_approx(editor.checks_progress.value, 0.6) and editor.checks_label.text.contains("Founding faces"),
		"checks: its progress and stage show the next frame (%.2f, %s)" % [editor.checks_progress.value, editor.checks_label.text])
	editor.checks_cancel_button.pressed.emit()
	await process_frame
	check(not editor.checks_progress.visible and editor.checks_cancel_button.disabled and editor.checks_label.text.contains("cancelled"),
		"checks: cancelled shows the next frame (%s)" % editor.checks_label.text)
	editor.checks_run_button.pressed.emit()
	await process_frame
	backend.finish_checks()
	await process_frame
	var rows: int = editor.check_rows.get_children().filter(func(c): return c is BaseButton).size()
	check(rows == 3 and not editor.checks_progress.visible and editor.checks_label.text.contains("done"),
		"checks: a finished run's three rows and its state show the next frame (%d rows, %s)" % [rows, editor.checks_label.text])
	editor.leave()
	editor.queue_free()
	await process_frame


# --- the inspect panel -----------------------------------------------------------------------

class AnimalSession:
	extends RefCounted
	var answer := {}
	func query(_name: String, _args) -> Variant:
		return answer


class InspectShell:
	extends RefCounted
	var session := AnimalSession.new()


func life_lines(panel: Control) -> Array:
	var out := []
	for c in panel.get_node("Margin/Stack/LifeFade/LifeScroll/Life").get_children():
		if c.is_queued_for_deletion():
			continue
		if c.has_node("What"):
			out.append(c.get_node("What").text)
		elif c is Label:
			out.append(c.text)
	return out


func test_inspect_life() -> void:
	var sh := InspectShell.new()
	var life := {"label": "frondgrazer", "origin": {"kind": "born", "how": "live_birth", "tick": 10},
		"parent": null, "offspring": [], "dropped": 0, "death": null,
		"events": [{"kind": "meal", "tick": 20, "foods": ["fronds"], "bout": "graze", "duration_s": 30.0}]}
	sh.session.answer = {"animal": {"label": "frondgrazer", "stage": "adult", "activity": "grazing"}, "life": life}
	var p = load("res://ui/inspect_panel.tscn").instantiate()
	p.shell = sh
	root.add_child(p)
	await process_frame
	p.open(7)
	var lines := life_lines(p)
	check(lines.size() == 2 and lines.any(func(t): return t.begins_with("born")) and lines.any(func(t): return t.begins_with("ate fronds")),
		"inspect: its birth and its meal are listed (%s)" % [lines])
	# The same record object, changed in place: a kill added.
	life["events"].append({"kind": "kill", "tick": 30, "prey": 55, "prey_species": "ripple-snail"})
	p.refresh()
	lines = life_lines(p)
	check(lines.size() == 3 and lines.has("killed #55 (ripple-snail)"), "inspect: an event added to the same record object shows (%s)" % [lines])
	# A new record (as each read is), one more event.
	var newer := life.duplicate(true)
	newer["events"].append({"kind": "injured", "tick": 40, "wound": 0.25, "by": 3})
	sh.session.answer = {"animal": {"label": "frondgrazer", "stage": "adult", "activity": "fleeing"}, "life": newer}
	p.refresh()
	lines = life_lines(p)
	check(lines.size() == 4 and lines.has("injured, wound 0.25 by #3"), "inspect: a new record's new event shows (%s)" % [lines])
	# No record any more, then one again.
	sh.session.answer = {"animal": {"label": "frondgrazer", "stage": "adult", "activity": "fleeing"}, "life": null}
	p.refresh()
	lines = life_lines(p)
	check(lines == ["No events recorded yet."], "inspect: no record says so (%s)" % [lines])
	sh.session.answer = {"animal": {"label": "frondgrazer", "stage": "adult", "activity": "fleeing"}, "life": newer}
	p.refresh()
	check(life_lines(p).size() == 4, "inspect: the record back lists its events again (%s)" % [life_lines(p)])
	p.queue_free()
	await process_frame


# --- the shell's inspect panel placement -----------------------------------------------------

class ColonyStub:
	extends RefCounted
	var active := true
	func inspect_top() -> float:
		return 300.0


func test_place_inspect() -> void:
	var shell = load("res://main.gd").new()
	var ui := Control.new()
	ui.size = Vector2(1920, 1080)
	root.add_child(ui)
	var panel = load("res://ui/inspect_panel.tscn").instantiate()
	ui.add_child(panel)
	var notices := Control.new()
	ui.add_child(notices)
	var colony := ColonyStub.new()
	shell.ui = ui
	shell.inspect = panel
	shell.notices = notices
	shell.colony = colony
	var left: float = shell.COLONY_INSPECT_LEFT
	var w: float = shell.COLONY_INSPECT_W
	var placed := func(top: float, bottom: float) -> bool:
		return panel.anchor_left == 0.0 and panel.anchor_right == 0.0 and panel.anchor_top == 0.0 and panel.anchor_bottom == 0.0 \
			and panel.offset_left == left and panel.offset_right == left + w and panel.offset_top == top \
			and panel.offset_bottom == bottom and panel.position == Vector2(left, top)
	shell._place_inspect()
	check(placed.call(300.0, 1080.0 - shell.COLONY_INSPECT_FOOT), "inspect place: framed under the HUD in colony mode (anchors %s, rect %s)" % [
		[panel.anchor_left, panel.anchor_right], panel.get_rect()])
	colony.active = false
	shell._place_inspect()
	check(panel.anchor_left == 1.0 and panel.anchor_right == 1.0, "inspect place: on the right outside colony mode")
	colony.active = true
	shell._place_inspect()
	check(placed.call(300.0, 1080.0 - shell.COLONY_INSPECT_FOOT), "inspect place: back in its frame after re-entering colony mode (anchors %s, rect %s)" % [
		[panel.anchor_left, panel.anchor_right], panel.get_rect()])
	# A resize: the shell's _fit_ui fits the canvas and the inspector, then places it.
	ui.size = Vector2(1600, 800)
	WindowFit.fit_inspector(panel, ui)
	shell._place_inspect()
	check(placed.call(300.0, 800.0 - shell.COLONY_INSPECT_FOOT), "inspect place: in its frame after a resize (rect %s)" % panel.get_rect())
	ui.queue_free()
	shell.free()
