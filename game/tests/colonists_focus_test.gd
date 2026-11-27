extends SceneTree
## REV-TABS 16: the Colonists tab opened while the roster is still on its way (the colony read
## pending) gives the keyboard and controller focus to the picked row when the first rows arrive,
## that row shown selected; unless the player moved the focus elsewhere meanwhile. Over the fake
## shell (tests/menu_tabs_fixture.gd) with a colony read held pending until the test lets it go.
## Headless, no renderer:
##   LIBGL_ALWAYS_SOFTWARE=1 godot --headless --path game --script res://tests/colonists_focus_test.gd

const Fixture := preload("res://tests/menu_tabs_fixture.gd")
const PageScene := preload("res://ui/tabbed_page/tabbed_page.tscn")

var failures := 0


## A session whose colony reads stay pending until `release()`.
class SlowSession:
	extends "res://tests/menu_tabs_fixture.gd".FakeSession
	var held := {}
	var released := false
	func query_send(name: String, args) -> int:
		var t := super(name, args)
		if name == "colony":
			held[t] = true
		return t
	func take_reply(ticket: int) -> Dictionary:
		if held.has(ticket) and not released:
			return {"state": "pending"}
		held.erase(ticket)
		return super(ticket)
	func release() -> void:
		released = true


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	await case(false)
	await case(true)
	print("colonists_focus_test: %s" % ("all passed" if failures == 0 else "%d FAILED" % failures))
	quit(1 if failures > 0 else 0)


func case(player_moves: bool) -> void:
	var shell = Fixture.shell()
	var slow := SlowSession.new()
	slow.replies = shell.session.replies
	shell.session = slow
	root.add_child(shell)
	var page: Control = PageScene.instantiate()
	page.shell = shell
	root.add_child(page)
	await process_frame
	var col = page.colonists
	page.open("colonists", true)
	await process_frame
	check(col._rows.is_empty(), "%s: no rows while the colony read is pending" % name_of(player_moves))
	var elsewhere: Control = page.buttons["settings"]
	if player_moves:
		elsewhere.grab_focus()
	slow.release()
	for i in 3:
		await process_frame
	var first: BaseButton = col._rows.get(418)
	var focus := root.gui_get_focus_owner()
	check(first != null and first.button_pressed and col.selected == 418,
		"%s: the first colonist's row shows selected once the rows arrive" % name_of(player_moves))
	if player_moves:
		check(focus == elsewhere, "%s: the focus stays where the player put it (%s)" % [name_of(player_moves), focus])
	else:
		check(focus == first, "%s: the picked row takes the focus (%s)" % [name_of(player_moves), focus])
	page.queue_free()
	shell.queue_free()
	await process_frame


func name_of(player_moves: bool) -> String:
	return "focus moved meanwhile" if player_moves else "focus left alone"


func check(ok: bool, what: String) -> void:
	if not ok:
		failures += 1
		print("  FAIL " + what)
	else:
		print("  ok   " + what)
