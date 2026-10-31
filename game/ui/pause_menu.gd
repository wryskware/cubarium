extends Control
## The pause menu: Resume, Summon colonists, Save, Load, New world, Field guide, Settings, Dev metrics, Quit. The shell
## (main.gd) owns what each does and when the menu shows; Esc never quits.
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

const ITEMS := [["resume", "Resume"], ["summon", "Summon colonists"], ["save", "Save"], ["load", "Load"], ["new", "New world"], ["map", "Map editor"], ["guide", "Field guide"], ["settings", "Settings"], ["metrics", "Dev metrics"], ["quit", "Quit"]]

## The shell (main.gd); null in the editor, which keeps the sample.
var shell: Node
var buttons := {}
var startup := false
## SUMMON-READY: whether Summon colonists shows, whether it is unlocked, and why not.
var summon := {"shown": false, "ready": false, "why": ""}

@onready var _world: Control = $World
@onready var _title: NeonTitle = $Center/Page/Body/Margin/Stack/Title
@onready var _body: Control = $Center/Page/Body
@onready var _items: Control = $Center/Page/Body/Margin/Stack/Items
@onready var _summon_note: Label = $Center/Page/Body/Margin/Stack/Items/SummonNote


func _ready() -> void:
	for item in ITEMS:
		var b: BaseButton = _items.get_node(String(item[0]).capitalize())
		b.pressed.connect(chosen.emit.bind(item[0]))
		buttons[item[0]] = b
	if shell == null:
		return
	visible = false
	# The live world shows through the scrim; the picture is the editor's stand-in.
	_world.visible = false


## The title hub offers Continue, Load, New world, Map editor, Settings and Quit; a running world
## keeps the ordinary pause hub and Resume.
func open(has_world: bool, continue_slot := "") -> void:
	startup = not has_world
	_body.offset_left = -430.0 if startup else -286.0
	_body.offset_right = 430.0 if startup else 286.0
	_body.offset_top = -380.0 if startup else -390.0
	_body.offset_bottom = 380.0 if startup else 390.0
	buttons["resume"].get_node("Content/Label").text = " Resume " if has_world else " Continue "
	buttons["resume"].disabled = not has_world and continue_slot == ""
	for item in ["save", "guide", "metrics"]:
		buttons[item].visible = has_world
	buttons["map"].visible = not has_world
	_world.visible = not has_world
	buttons["save"].disabled = not has_world
	buttons["metrics"].disabled = not has_world
	buttons["guide"].disabled = not has_world
	_title.title = "Paused" if has_world else "Cubarium"
	_show_summon()
	visible = true
	focus_first()


## SUMMON-READY: Summon colonists shown (`shown`), unlocked (`ready`) or disabled with `why`
## under it. Hidden on the title hub whatever it is told.
func set_summon(shown: bool, ready: bool, why: String) -> void:
	summon = {"shown": shown, "ready": ready, "why": why}
	_show_summon()


func _show_summon() -> void:
	var b: BaseButton = buttons["summon"]
	var on: bool = summon["shown"] and not startup
	var had_focus := b.has_focus()
	b.visible = on
	b.disabled = not (on and summon["ready"])
	_summon_note.text = summon["why"] if on and not summon["ready"] else ""
	_summon_note.visible = _summon_note.text != ""
	if had_focus and (b.disabled or not b.visible) and visible:
		focus_first()


func focus_first() -> void:
	for item in ITEMS:
		var b: BaseButton = buttons[item[0]]
		if b.visible and not b.disabled:
			b.grab_focus()
			return
