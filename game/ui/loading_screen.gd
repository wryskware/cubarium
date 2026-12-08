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
## change): the picture of the save being opened when no world is running (SAVE-BACKDROP: its
## backdrop, else its thumbnail, else the title's stand-in world picture), the neon scrim, the
## busy panel's MainPanel frame and margins, a Kicker "Loading", the save's name in BodyText,
## the round 4 dot-row progress, and under it a SmallText line naming the part under way.
##
## LOAD-PROGRESS: the shell drives the row as a determinate bar (`show_progress`, from
## ui/load_bar.gd's weighted parts) with its percentage; until the first reading it sweeps as
## before. The row eases toward each reading on the frame clock (`_process`, EASE_RATE) and
## never moves backwards. Both move on Godot's main thread: they stop if that thread stalls;
## Godot draws nothing then (its renderer runs on the main thread), so no animation can move
## through a stall. Without a shell (the editor, or a picture of the scene) it shows its
## sample.

## How fast the bar closes on a reading: the share of the gap closed in a second is
## 1 - exp(-EASE_RATE) (interim).
const EASE_RATE := 5.0

const SavePicture := preload("res://ui/save_picture.gd")

## The shell (main.gd); null in the editor or a picture, which keeps the sample.
var shell: Node
## The latest reading (0 to 1) and where the bar is drawn now; both only rise while open.
var target := 0.0
var shown := 0.0

@onready var _world: TextureRect = $World
## The save's own picture in `_world` (SAVE-BACKDROP).
var picture: SavePicture
@onready var _text: Label = %Text
@onready var progress: Control = %Progress
@onready var _part: Label = %Part


func _ready() -> void:
	picture = SavePicture.new(_world)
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
	set_process(false)


## Show `what` (what is loading). `backdrop`: a picture behind the scrim (no world is running
## to show through it): the picture of the save in folder `save_dir` (SAVE-BACKDROP,
## ui/save_picture.gd), or the stand-in for "" or a save with none; kept as first opened while
## the screen stays up.
func open(what: String, backdrop: bool, save_dir := "") -> void:
	_text.text = what
	if not visible:
		_world.visible = backdrop
		picture.show_save(save_dir if backdrop else "")
		target = 0.0
		shown = 0.0
		_part.text = ""
		progress.indeterminate = true
	visible = true
	progress.set_process(progress.indeterminate)
	set_process(true)
	grab_focus()


## The bar's reading `value` (0 to 1; a lower one than before is ignored) and the line under
## it naming the part under way.
func show_progress(value: float, line: String) -> void:
	if progress.indeterminate:
		progress.indeterminate = false
		progress.value = shown
	target = maxf(target, clampf(value, 0.0, 1.0))
	_part.text = line


## The line under the bar.
func part_says() -> String:
	return _part.text


func _process(delta: float) -> void:
	if progress.indeterminate:
		return
	shown = minf(target, shown + (target - shown) * (1.0 - exp(-delta * EASE_RATE)) + 1e-4)
	progress.value = shown


func said() -> String:
	return _text.text


func close() -> void:
	if has_focus():
		release_focus()
	visible = false
	progress.set_process(false)
	set_process(false)


func _gui_input(_event: InputEvent) -> void:
	accept_event()
