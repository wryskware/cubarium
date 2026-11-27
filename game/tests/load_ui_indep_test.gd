extends SceneTree
## LOAD-UI-TESTS (independent of the implementer's tests): the loading screen, its bar and the
## Settings scroll, headless, against a fake session (no terrain, no world ticks) and a fake
## view, driven through the shell as a viewer would (clicks, keys, the shell's own load calls):
##   godot --headless --path game --script res://tests/load_ui_indep_test.gd
## Expectations come from Wrysk's asks (2026-10-25), not from the code's output:
## - from the moment a load is asked for the menu goes away and stays away, and the loading
##   screen takes every click and key until the new world's first frame; installing the
##   world alone doesn't clear it; a failed Continue brings the title back, saying why;
## - the bar never moves back at any frame and never shows full before the first frame;
## - a save part appears only when a running world is saved first;
## - a warm-up counter still reading "ready" from the last world doesn't fill the view part,
##   on a second load too;
## - stored part times are per world size: a size differing only in depth uses none of them;
## - the Settings page reopens at the top.
## A sampler on process_frame records every frame while a load is up. Prints PASS/FAIL
## lines; exits 0 only if all passed.

const MAIN := preload("res://main.tscn")
const Saves := preload("res://ui/saves.gd")
const LoadBar := preload("res://ui/load_bar.gd")

var failures := 0
var main
var fake
var view
var samples: Array = []
var recording := false


class FakeSession extends RefCounted:
	var live := false
	var home_path := ""
	var generation := 0
	var rows: Array = []
	var notices: Array = []
	var save_notices: Array = []
	## "hold": the load waits for the test to report its parts and `finish_load`; "fail".
	var load_mode := "hold"
	var held_load := {}
	var load_calls := 0
	var pause_calls := 0
	var load := {"part": "", "done": 0, "total": 0, "step": "", "size": [0, 0, 0], "loads": 0,
		"read_s": 0.0, "rebuild_s": 0.0, "bytes": 0}

	func status() -> Dictionary:
		return {"running": live, "paused": true, "saving": false, "loading": not held_load.is_empty(),
			"generation": generation, "load": load.duplicate()}
	func founding() -> Dictionary:
		return {"state": "done"}
	func home() -> String:
		return home_path if live else ""
	func attach_home(path: String) -> void:
		home_path = path
	func pause() -> void:
		pause_calls += 1
	func resume() -> void:
		pass
	func cancel() -> void:
		pass
	func close() -> void:
		live = false
	func query(kind: String, _args):
		return rows if kind == "saves" else {}
	func query_send(_kind: String, _args) -> int:
		return -1
	func take_reply(_ticket: int):
		return null
	func take_notices() -> Array:
		var result := notices
		notices = []
		return result
	func take_save_notices() -> Array:
		var result := save_notices
		save_notices = []
		return result
	## The running world's autosave lands at once, or (hold_save) at `release_save`.
	var hold_save := false
	var held_save := false
	func autosave() -> String:
		if hold_save:
			held_save = true
			return ""
		release_save()
		return ""
	func release_save() -> void:
		held_save = false
		DirAccess.make_dir_recursive_absolute(home_path)
		save_notices.append({"kind": "autosaved", "path": home_path, "requested": true})
	func load_with_home(_path: String, attached: String) -> void:
		load_calls += 1
		if load_mode == "fail":
			notices.append({"kind": "load_failed", "text": "fixture broken save"})
			return
		held_load = {"home": attached}
		load["part"] = "read"
		load["done"] = 0
		load["total"] = 0
	func read(done: int, total: int) -> void:
		load["part"] = "read"
		load["done"] = done
		load["total"] = total
	func rebuild(done: int, total: int) -> void:
		load["part"] = "rebuild"
		load["done"] = done
		load["total"] = total
		load["step"] = "step %d" % done
	func finish_load(read_s: float, rebuild_s: float, size: Array) -> void:
		home_path = held_load["home"]
		held_load = {}
		live = true
		generation += 1
		load = {"part": "", "done": 0, "total": 0, "step": "", "size": size, "loads": int(load["loads"]) + 1,
			"read_s": read_s, "rebuild_s": rebuild_s, "bytes": 100}
		notices.append({"kind": "loaded"})


class FakeRenderer extends RefCounted:
	var warm := {"done": 0, "total": 0, "phase": "", "ready": false}
	func warm_progress() -> Dictionary:
		return warm.duplicate()


## The view, as far as the shell asks it: which world its newest frame shows.
class FakeView extends Node:
	var frame_generation := 7
	var lighting_ready := false
	var input_enabled := true
	var renderer = null
	func reset_framing() -> void:
		pass
	func stop_follow() -> void:
		pass
	func set_highlight(_id: int) -> void:
		pass
	func follow(_id: int) -> void:
		pass
	func capture(_size: Vector2i) -> Image:
		return null
	func fine_detail() -> String:
		return "normal"
	func fine_animal_draw() -> String:
		return "skin"


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	print(("PASS " if ok else "FAIL ") + what)
	if not ok:
		failures += 1


func frames(n: int) -> void:
	for i in n:
		await process_frame


## Real seconds, frames running (and sampled) meanwhile.
func wait_s(s: float) -> void:
	await create_timer(s).timeout
	await process_frame


## Every frame while recording: what the viewer could see and reach.
func _sample() -> void:
	if not recording or main == null:
		return
	var up: bool = main.loading.visible
	samples.append({"up": up, "value": main.loading.progress.value, "target": main.loading.target,
		"indeterminate": main.loading.progress.indeterminate, "menu": main.menu.visible,
		"slots": main.slots.visible, "picker": main.picker.visible, "tabbed": main.tabbed.visible,
		"dialog": main.dialog.is_open(), "text": main.loading_says(),
		"line": main.loading.part_says() if up else ""})


func up_samples() -> Array:
	return samples.filter(func(s): return s["up"])


## The drawn bar's value never falls on any frame it is shown as a bar.
func bar_never_falls() -> bool:
	var last := -1.0
	for s in up_samples():
		if s["indeterminate"]:
			continue
		if s["value"] < last - 1e-9:
			return false
		last = s["value"]
	return true


func any_says(word: String) -> bool:
	return up_samples().any(func(s): return s["text"].contains(word) or s["line"].contains(word))


func centre_of(c: Control) -> Vector2:
	return c.get_global_transform_with_canvas() * (c.size / 2.0)


func click(at: Vector2) -> void:
	for pressed in [true, false]:
		var e := InputEventMouseButton.new()
		e.button_index = MOUSE_BUTTON_LEFT
		e.pressed = pressed
		e.position = at
		e.global_position = at
		root.push_input(e)
		await process_frame


func key(k: Key) -> void:
	for pressed in [true, false]:
		var e := InputEventKey.new()
		e.keycode = k
		e.physical_keycode = k
		e.pressed = pressed
		root.push_input(e)
		await process_frame


func slot(name: String, size: Array) -> void:
	var dir: String = main.saves.path_of(name)
	DirAccess.make_dir_recursive_absolute(dir)
	var f := FileAccess.open(dir.path_join("meta.json"), FileAccess.WRITE)
	f.store_string(JSON.stringify({"size": size}))
	f.close()
	fake.rows.append({"name": name, "loadable": true})


## The held load reads its bytes, rebuilds in four steps and installs.
func read_rebuild_install(size: Array, read_s := 0.2, rebuild_s := 0.4) -> void:
	for d in [0, 40, 80, 100]:
		fake.read(d, 100)
		await frames(2)
	for s in 4:
		fake.rebuild(s, 4)
		await frames(2)
	fake.finish_load(read_s, rebuild_s, size)
	await frames(3)


## The view draws the new world, and the shell settles (the loaded world's own autosave).
func draw_new_world() -> void:
	view.frame_generation += 1
	await frames(4)


func run() -> void:
	var temp := "/tmp/cubarium-load-ui-indep-%d" % Time.get_ticks_usec()
	main = MAIN.instantiate()
	main.saves_root = temp.path_join("saves")
	main.settings_path = temp.path_join("shell.cfg")
	main.quit_hook = func(): pass
	root.add_child(main)
	await frames(2)
	fake = FakeSession.new()
	main.session = fake
	view = FakeView.new()
	main.add_child(view)
	main.world_view = view
	process_frame.connect(_sample)

	await continue_takes_everything()
	await failed_continue_brings_the_title_back()
	await save_part_only_when_saving()
	await stale_warm_on_second_load()
	await stored_times_per_size()
	await never_shows_full_before_the_frame()
	await settings_reopen_at_top()

	recording = false
	main.queue_free()
	await frames(2)
	Saves.remove_tree(temp)
	Saves.remove_tree(temp.path_join("saves") + ".staging")
	print("LOAD UI INDEP TEST: %d failures" % failures)
	quit(0 if failures == 0 else 1)


## Continue from the title (no world running): from the click to the first frame, the
## menu and every screen stay hidden on every frame, no click or key reaches the shell, the
## install alone doesn't clear the screen, and the bar never falls or fills early.
func continue_takes_everything() -> void:
	slot("World 1 (autosave)", [64, 32, 16])
	main.open_menu()
	await frames(2)
	var cont: Control = main.menu.buttons["resume"]
	var cont_at := centre_of(cont)
	var load_at := centre_of(main.menu.buttons["load"])
	check(main.menu.visible and not cont.disabled, "A: the title offers Continue")
	samples.clear()
	recording = true
	await click(cont_at)
	check(main.loading.visible and fake.load_calls == 1, "A: Continue asks for one load and the screen is up")
	check(not main.menu.visible, "A: the menu went away")

	var pauses: int = fake.pause_calls
	await click(cont_at)
	await click(load_at)
	await key(KEY_ESCAPE)
	await key(KEY_P)
	await key(KEY_DOWN)
	await key(KEY_ENTER)
	await key(KEY_BACKSLASH)
	await frames(2)
	check(fake.load_calls == 1, "A: clicks on Continue's and Load's places start nothing (%d loads)" % fake.load_calls)
	check(fake.pause_calls == pauses and not main.player_paused, "A: P and Esc reach no pause or menu")
	check(main.loading.visible and not main.menu.visible and not main.slots.visible and not main.metrics.visible,
		"A: after the clicks and keys, still the loading screen alone")

	await read_rebuild_install([64, 32, 16])
	await frames(30)
	await wait_s(0.3)
	check(main.has_world() and main.loading.visible, "A: installed, not drawn: the screen stays")
	check(main.loading.target < 1.0 and main.loading.progress.value < 1.0,
		"A: installed, not drawn: the bar is not full (%.4f)" % main.loading.target)
	await draw_new_world()
	check(not main.loading.visible and not main.overlay_open(), "A: the first frame clears it, nothing over the world")
	recording = false
	var ups := up_samples()
	check(ups.size() > 40, "A: frames sampled while up: %d" % ups.size())
	check(ups.all(func(s): return not (s["menu"] or s["slots"] or s["picker"] or s["tabbed"] or s["dialog"])),
		"A: on every frame while loading, no menu, screen or dialog shows")
	check(bar_never_falls(), "A: the drawn bar never falls on any frame")
	check(ups.all(func(s): return s["target"] < 1.0), "A: the bar's reading is below full on every frame before the first")
	check(not any_says("Saving"), "A: no world was running: no save part is said")


## A Continue that fails clears the screen and brings back the title, saying why.
func failed_continue_brings_the_title_back() -> void:
	fake.live = false
	main.close_all()
	main.open_menu()
	await frames(2)
	fake.load_mode = "fail"
	var before: int = fake.load_calls
	await click(centre_of(main.menu.buttons["resume"]))
	await frames(3)
	check(fake.load_calls == before + 1, "B: Continue asked for the load")
	check(not main.loading.visible, "B: the failed load cleared the screen")
	check(main.menu.visible and main.menu.is_visible_in_tree(), "B: the title is back")
	check(main.notices.said.any(func(t): return t.contains("fixture broken save")),
		"B: the reason is said: %s" % [main.notices.said.slice(-2)])
	fake.load_mode = "hold"
	main.close_all()


## Loading the running world's own autosave saves nothing first: no save part. Loading
## another slot over a running world does (the positive control).
func save_part_only_when_saving() -> void:
	slot("World 2", [64, 32, 16])
	fake.live = true
	fake.home_path = main.saves.path_of("World 1 (autosave)")
	main.close_all()
	await frames(2)
	samples.clear()
	recording = true
	main.load_slot("World 1 (autosave)")
	await frames(2)
	check(main.loading.visible and fake.load_calls > 0 and not fake.held_load.is_empty(),
		"C: the running world's own autosave loads at once")
	await read_rebuild_install([64, 32, 16])
	await draw_new_world()
	recording = false
	check(not any_says("Saving"), "C: its own autosave: no save part is said")

	samples.clear()
	recording = true
	fake.hold_save = true
	main.load_slot("World 2")
	await frames(6)
	check(main.loading.visible and fake.held_save and fake.held_load.is_empty(),
		"C: another slot over a running world: the save runs first, under the screen")
	fake.hold_save = false
	fake.release_save()
	await frames(3)
	await read_rebuild_install([64, 32, 16])
	await draw_new_world()
	recording = false
	check(any_says("Saving"), "C: another slot over a running world: the save is said")
	check(bar_never_falls(), "C: the bar never falls across save, read, rebuild and view")


## A second load of the same size, the renderer still reporting the last world ready:
## the view part stays on time until the counter says "not ready", then follows it.
func stale_warm_on_second_load() -> void:
	var r := FakeRenderer.new()
	view.renderer = r
	slot("World 4", [80, 40, 16])
	fake.live = false
	main.close_all()
	main.load_slot("World 4")
	await frames(2)
	await read_rebuild_install([80, 40, 16])
	r.warm = {"done": 2, "total": 10, "phase": "a", "ready": false}
	await frames(3)
	r.warm = {"done": 10, "total": 10, "phase": "", "ready": true}
	await frames(3)
	await draw_new_world()
	check(not main.loading.visible, "D: the first load (counter seen) finished")

	# Next time this size's view is slow: its share is 600 / 602 of the bar.
	main.record_load_s("80x40x16", {"read": 1.0, "rebuild": 1.0, "view": 600.0})
	fake.live = false
	main.close_all()
	main.load_slot("World 4")
	await frames(2)
	await read_rebuild_install([80, 40, 16])
	await frames(30)
	await wait_s(0.3)
	var view_at := 2.0 / 602.0
	var view_share := 600.0 / 602.0
	check(main.loading.visible and main.loading.target < view_at + view_share * 0.5,
		"D: the last world's \"ready\" reading doesn't fill the view on the second load (%.3f)" % main.loading.target)
	r.warm = {"done": 3, "total": 10, "phase": "b", "ready": false}
	await frames(3)
	var want := view_at + view_share * 0.3
	check(absf(main.loading.target - want) < 2e-3,
		"D: then this world's counter drives it: %.4f, want %.4f" % [main.loading.target, want])
	r.warm = {"done": 10, "total": 10, "phase": "", "ready": true}
	await draw_new_world()
	view.renderer = null


## A load of 72x36x16 (read 0.01 s, rebuild 10 s) keeps its times; they never weigh a
## 72x36x32 load (same width and height), whose own times go under its own size, leaving the
## other's as they were; the next 72x36x16 load uses them (the positive control).
func stored_times_per_size() -> void:
	slot("Deep A", [72, 36, 16])
	slot("Deep B", [72, 36, 32])
	fake.live = false
	main.close_all()
	main.load_slot("Deep A")
	await frames(2)
	await read_rebuild_install([72, 36, 16], 0.01, 10.0)
	await draw_new_world()
	var cfg := ConfigFile.new()
	cfg.load(main.settings_path)
	var a_times = cfg.get_value("load_s", "72x36x16", {})
	check(a_times is Dictionary and a_times.get("read", -1.0) == 0.01 and a_times.get("rebuild", -1.0) == 10.0,
		"E: the 72x36x16 load's read and rebuild times are kept: %s" % [a_times])

	fake.live = false
	main.close_all()
	main.load_slot("Deep B")
	await frames(2)
	fake.read(50, 100)
	await frames(3)
	var d: Dictionary = LoadBar.DEFAULT_S
	var want: float = d["read"] / (d["read"] + d["rebuild"] + d["view"]) * 0.5
	check(absf(main.loading.target - want) < 1e-4,
		"E: half read of 72x36x32, no history of its own: no-history weights (%.4f, want %.4f)" % [main.loading.target, want])
	fake.finish_load(0.25, 0.75, [72, 36, 32])
	await frames(3)
	await draw_new_world()
	cfg = ConfigFile.new()
	cfg.load(main.settings_path)
	var a = cfg.get_value("load_s", "72x36x16", {})
	var b = cfg.get_value("load_s", "72x36x32", {})
	check(a == a_times, "E: the 72x36x16 times are untouched by the other load: %s" % [a])
	check(b is Dictionary and b.get("read", -1.0) == 0.25 and b.get("rebuild", -1.0) == 0.75 and b.get("view", 0.0) > 0.0,
		"E: the 72x36x32 load's times kept under its own size: %s" % [b])

	# Positive control: 72x36x16 again; its read was 0.01 of over 10 s, so half read is a sliver.
	fake.live = false
	main.close_all()
	main.load_slot("Deep A")
	await frames(2)
	fake.read(50, 100)
	await frames(3)
	check(main.loading.target < 0.002, "E: the stored size's own times weigh its bar (%.4f)" % main.loading.target)
	fake.finish_load(0.1, 0.1, [72, 36, 16])
	await frames(3)
	await draw_new_world()


## A cached view took 0.6 s last time (read 2 s, rebuild 6 s); this time it is slower. While
## it waits, the bar as drawn (its percentage, its row) is never full.
func never_shows_full_before_the_frame() -> void:
	slot("Warm", [32, 32, 16])
	main.record_load_s("32x32x16", {"read": 2.0, "rebuild": 6.0, "view": 0.6})
	fake.live = false
	main.close_all()
	samples.clear()
	recording = true
	main.load_slot("Warm")
	await frames(2)
	await read_rebuild_install([32, 32, 16], 2.0, 6.0)
	await wait_s(3.0)
	check(main.loading.visible, "G: still waiting for the first frame")
	var worst := 0.0
	for s in up_samples():
		if not s["indeterminate"]:
			worst = maxf(worst, s["value"])
	check(NeonDotProgress.percent_of(worst) < 100,
		"G: the percentage drawn stays under 100 %% until the first frame (bar %.4f draws \"%d%%\")" % [worst, NeonDotProgress.percent_of(worst)])
	await draw_new_world()
	recording = false
	check(not main.loading.visible, "G: the first frame clears it")


## Settings, scrolled to its end and closed, opens again at the top (through the shell).
func settings_reopen_at_top() -> void:
	main.close_all()
	main.open_menu()
	await frames(2)
	main.open_settings()
	await frames(3)
	var settings: Control = main.tabbed.settings
	var scroll: ScrollContainer = settings.scroll
	var spacer := Control.new()
	spacer.custom_minimum_size = Vector2(0, 3000)
	var form: Control = settings.get_node("%Form")
	form.add_child(spacer)
	form.move_child(spacer, 1)
	await frames(3)
	scroll.scroll_vertical = int(scroll.get_v_scroll_bar().max_value)
	await frames(3)
	check(scroll.scroll_vertical > 500, "H: scrolled down (%d)" % scroll.scroll_vertical)
	main.close_tabbed()
	await frames(2)
	main.open_settings()
	await frames(3)
	check(main.tabbed.visible and scroll.scroll_vertical == 0, "H: reopened, Settings is at the top (%d)" % scroll.scroll_vertical)
	spacer.queue_free()
	main.close_tabbed()
	await frames(2)
