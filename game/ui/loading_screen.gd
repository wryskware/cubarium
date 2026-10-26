extends Control
## **The loading screen** (UI-LOAD, Wrysk 2026-10-25: "when you click continue on from load,
## nothing happens and you can keep clicking other things while the world loads in the
## background without telling you anything. there should be a loading screen."). The shell
## (main.gd) opens it the moment a load is asked for (Continue, a slot's Load, a founded new
## world) and closes it once the new world's first frame is drawn, or when the load fails.
## While it is open it covers the whole shell and takes every input: the root stops the
## mouse, holds the focus (its neighbours are itself, so no key or pad press moves focus to
## anything behind it) and accepts every event it gets; the shell's own shortcuts are held
## back in main.gd's `_input`.
##
## The look is loading_screen.tscn, from the kit's pieces only (all interim, Wrysk's to
## change): the title's stand-in world picture when no world is running, the neon scrim, the
## busy panel's MainPanel frame and margins, a Kicker "Loading", the save's name in BodyText,
## and the round 4 dot-row progress sweeping (indeterminate, no percentage). The sweep moves
## on Godot's main thread (`_process`): it stops if that thread stalls; Godot draws nothing
## then (its renderer runs on the main thread), so no animation can move through a stall.
## Without a shell (the editor, or a picture of the scene) it shows its sample.

## The shell (main.gd); null in the editor or a picture, which keeps the sample.
var shell: Node

@onready var _world: Control = $World
@onready var _text: Label = %Text
@onready var progress: Control = %Progress


func _ready() -> void:
	mouse_filter = Control.MOUSE_FILTER_STOP
	focus_mode = Control.FOCUS_ALL
	var me := NodePath(".")
	focus_neighbor_left = me
	focus_neighbor_top = me
	focus_neighbor_right = me
	focus_neighbor_bottom = me
	focus_next = me
	focus_previous = me
	if shell == null:
		return
	visible = false
	progress.set_process(false)


## Show `what` (what is loading). `backdrop`: the stand-in world picture behind the scrim
## (no world is running to show through it); kept as first opened while the screen stays up.
func open(what: String, backdrop: bool) -> void:
	_text.text = what
	if not visible:
		_world.visible = backdrop
	visible = true
	progress.set_process(true)
	grab_focus()


func said() -> String:
	return _text.text


func close() -> void:
	if has_focus():
		release_focus()
	visible = false
	progress.set_process(false)


func _gui_input(_event: InputEvent) -> void:
	accept_event()
