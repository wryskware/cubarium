extends Control
## The pause menu: Resume, Summon colonists, Save, Load, New world, Field guide, Settings, Dev metrics, Quit. The shell
## (main.gd) owns what each does and when the menu shows; Esc never quits.
##
## With no world running it is the main screen instead (ui/main_screen.tscn, the title on the
## world, round 5 main screen C): Continue, Load, New world, Map editor, Settings and Quit,
## and a card for the save Continue opens. Its buttons emit `chosen` with the same ids
## ("resume" is Continue) and stand in `buttons` for the hub's while it shows.
##
## Summon colonists (SUMMON-READY) shows on a running world with no colonists: unlocked while
## the world passes the readiness check, otherwise disabled with the check's words under it
## (`set_summon`). Choosing it opens the summon page (ui/summon_page.tscn, SUMMON-AGES: the
## party's ages) in its place.
##
## The look is pause_menu.tscn, laid out in the editor from ui/neon/ (the field guide's
## frame, scrim and buttons): this script only wires it. Each item is the NeonButton under
## Items named after its id ("new" is New, "guide" is Guide, ...). Without a shell (opened
## in the editor, or by itself) the scene's sample stays as it is.

signal chosen(item: String)

const ITEMS := [["resume", "Resume"], ["summon", "Summon colonists"], ["save", "Save"], ["load", "Load"], ["new", "New world"], ["guide", "Field guide"], ["settings", "Settings"], ["metrics", "Dev metrics"], ["quit", "Quit"]]

## The shell (main.gd); null in the editor, which keeps the sample.
var shell: Node
## The buttons by item id: the main screen's while it shows (it alone has "map"), the hub's
## otherwise.
var buttons := {}
var startup := false
## The main screen (ui/main_screen.gd), shown in the hub's place while no world runs.
var main_screen: Control
var _hub_buttons := {}
## SUMMON-READY: whether Summon colonists shows, whether it is unlocked, and why not.
var summon := {"shown": false, "ready": false, "why": ""}

@onready var _world: Control = $World
@onready var _scrim: Control = $Scrim
@onready var _center: Control = $Center
@onready var _items: Control = $Center/Page/Body/Margin/Stack/Items
@onready var _summon_note: Label = $Center/Page/Body/Margin/Stack/Items/SummonNote


func _ready() -> void:
	for item in ITEMS:
		var b: BaseButton = _items.get_node(String(item[0]).capitalize())
		b.pressed.connect(chosen.emit.bind(item[0]))
		_hub_buttons[item[0]] = b
	main_screen = $MainScreen
	main_screen.chosen.connect(chosen.emit)
	buttons = _hub_buttons.merged(main_screen.buttons)
	if shell == null:
		return
	visible = false
	# The live world shows through the scrim; the picture is the editor's stand-in.
	_world.visible = false


## With a world: the ordinary pause hub and Resume. Without: the main screen, its card for
## `continue_save` (the saves list's entry Continue opens; {} for none, which disables Continue).
func open(has_world: bool, continue_save := {}) -> void:
	startup = not has_world
	main_screen.visible = startup
	_scrim.visible = not startup
	_center.visible = not startup
	if startup:
		main_screen.show_save(continue_save)
	buttons = _hub_buttons.merged(main_screen.buttons, startup)
	for item in ["save", "guide", "metrics"]:
		_hub_buttons[item].visible = has_world
		_hub_buttons[item].disabled = not has_world
	_show_summon()
	visible = true
	focus_first()


## SUMMON-READY: Summon colonists shown (`shown`), unlocked (`ready`) or disabled with `why`
## under it. Hidden on the main screen whatever it is told.
func set_summon(shown: bool, ready: bool, why: String) -> void:
	summon = {"shown": shown, "ready": ready, "why": why}
	_show_summon()


func _show_summon() -> void:
	var b: BaseButton = _hub_buttons["summon"]
	var on: bool = summon["shown"] and not startup
	var had_focus := b.has_focus()
	b.visible = on
	b.disabled = not (on and summon["ready"])
	_summon_note.text = summon["why"] if on and not summon["ready"] else ""
	_summon_note.visible = _summon_note.text != ""
	if had_focus and (b.disabled or not b.visible) and visible:
		focus_first()


func focus_first() -> void:
	if startup:
		main_screen.focus_first()
		return
	for item in ITEMS:
		var b: BaseButton = _hub_buttons[item[0]]
		if b.visible and not b.disabled:
			b.grab_focus()
			return
