extends SceneTree
## VRAM-FIT: the notice the player reads while the world is drawn smaller, or not at all, for
## want of video memory. Headless, no renderer (a stub view reports the state):
##   godot --headless --path game --script res://tests/video_memory_notice_test.gd
## Checks: no notice at full quality; one held notice while the state is reduced, its words
## following the state (plain for a smaller picture, a warning when nothing is drawn), never
## a second one; it stays past the timed notices' life; it fades out once full quality is
## back; the words carry no numbers. Prints PASS/FAIL lines; exits 0 only if all passed.

const Main := preload("res://main.gd")
const Notices := preload("res://ui/notices.tscn")

var failures := 0


class StubView extends Node:
	var state := 0

	func video_memory_state() -> int:
		return state


func check(ok: bool, what: String) -> void:
	if ok:
		print("PASS ", what)
	else:
		print("FAIL ", what)
		failures += 1


func _initialize() -> void:
	run()


func held_texts(notices: Node) -> Array:
	var out := []
	for c in notices.get_children():
		if not c.is_queued_for_deletion():
			out.append((c.get_node("Margin/Text") as Label).text)
	return out


func run() -> void:
	var view := StubView.new()
	root.add_child(view)
	var notices = Notices.instantiate()
	notices.shell = view  # not null: the scene's samples go
	root.add_child(notices)
	var main: Node = Main.new()
	main.notices = notices
	main.world_view = view
	await process_frame

	main._show_video_memory()
	check(held_texts(notices).is_empty(), "full quality: no notice")

	view.state = 2
	main._show_video_memory()
	var shown := held_texts(notices)
	check(shown.size() == 1 and "lower resolution" in shown[0], "a smaller picture: one notice saying so (%s)" % [shown])
	var label: Label = notices.get_child(0).get_node("Margin/Text")
	check(label.theme_type_variation == &"SmallText", "a smaller picture is a plain notice")
	for i in 3:
		main._show_video_memory()
	check(held_texts(notices).size() == 1, "asked again: still one notice")

	view.state = 3
	main._show_video_memory()
	shown = held_texts(notices)
	check(shown.size() == 1 and "video memory is full" in shown[0] and "Retrying" in shown[0], "nothing drawn: the same notice says so (%s)" % [shown])
	check(label.theme_type_variation == &"WarningText", "nothing drawn is a warning")

	# Longer than a timed warning stays (SHOWN_S x 2 + fade).
	await create_timer(notices.SHOWN_S * 2.0 + notices.FADE_S + 0.5).timeout
	check(held_texts(notices).size() == 1 and notices.get_child(0).modulate.a > 0.99, "a held notice outlives the timed ones")

	view.state = 1
	main._show_video_memory()
	check("lower quality" in held_texts(notices)[0], "plants drawn simpler: lower quality")

	view.state = 0
	main._show_video_memory()
	check(not notices.holding("video memory"), "full quality again: the notice is let go")
	await create_timer(notices.FADE_S + 0.3).timeout
	check(held_texts(notices).is_empty(), "and it has faded out")

	var digits := RegEx.create_from_string("[0-9]")
	var plain := true
	for s in range(4):
		if digits.search(Main.video_memory_notice(s)) != null:
			plain = false
	check(plain, "no numbers in the notices")
	check(Main.video_memory_notice(0) == "" and Main.video_memory_notice(9) == "", "no notice for full quality or an unknown state")

	main.free()
	print("VIDEO MEMORY NOTICE TEST: %d failure(s)" % failures)
	quit(1 if failures > 0 else 0)
