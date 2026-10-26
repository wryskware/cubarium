extends Control
## SUMMON-AGES: the page Summon colonists opens (Wrysk, 2026-10-25: "on an easy start theyre
## all young adults, but on a different start youd have a mix for some more challenge"). Pick
## the landing party's ages, Young adults (selected when it opens) or Mixed ages, then Summon,
## or Back to the pause menu without summoning. The shell (main.gd) hides the menu while this
## page is up and sends the summon edit with `ages` ("young" or "mixed").
##
## The look is summon_page.tscn, laid out from ui/neon/ (the dialog's frame and buttons, the
## save slots' selectable rows): this script only wires it. Without a shell (opened in the
## editor, or by itself) the scene's sample stays as it is.

signal summon(ages: String)
signal back

## The ages each row stands for, in the order shown.
const AGES := ["young", "mixed"]

## The shell (main.gd); null in the editor, which keeps the sample.
var shell: Node
## The ages picked: "young" or "mixed".
var ages := "young"
var rows := {}

@onready var _world: Control = $World
@onready var _choices: Control = $Center/Page/Body/Margin/Stack/Choices
@onready var back_button: BaseButton = $Center/Page/Body/Margin/Stack/ActionsMargin/Actions/Back
@onready var summon_button: BaseButton = $Center/Page/Body/Margin/Stack/ActionsMargin/Actions/Summon


func _ready() -> void:
	var group := ButtonGroup.new()
	for a in AGES:
		var row: BaseButton = _choices.get_node(String(a).capitalize())
		row.button_group = group
		row.pressed.connect(choose.bind(a))
		rows[a] = row
	back_button.pressed.connect(back.emit)
	summon_button.pressed.connect(confirm)
	choose(ages)
	if shell == null:
		return
	visible = false
	# The live world shows through the scrim; the picture is the editor's stand-in.
	_world.visible = false


## Show the page with Young adults picked and focused.
func open() -> void:
	choose("young")
	summon_button.disabled = false
	visible = true
	focus_first()


func focus_first() -> void:
	rows[ages].grab_focus()


## Pick `which` ("young" or "mixed"); anything else is ignored.
func choose(which: String) -> void:
	if not rows.has(which):
		return
	ages = which
	for a in rows:
		rows[a].set_pressed_no_signal(a == which)
		rows[a].queue_redraw()


## Summon with the picked ages (once: the button stays off until the page opens again).
func confirm() -> void:
	if not visible or summon_button.disabled:
		return
	summon_button.disabled = true
	summon.emit(ages)
