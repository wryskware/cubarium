extends RefCounted
## DRONE-THIRD (Wrysk, card 20261210-cmuup: "we should have a framebuffer that renders onto the
## eyes, not color them into the model"): the colony AI drone's face, a small picture the game
## draws and the renderer puts on the drone's screen (`WorldRenderer.set_drone_face`), one
## pixel a voxel of the glass. Row 0 is the top, column 0 the left as one faces the drone. A
## pixel at least half opaque glows its colour; a clear one shows the dark glass.
##
## The default face is the concept's: two blue pixel-block eyes (`art/drone/model.py`'s
## `eye_mask`: three by three blocks a side, round-cornered), which blink every few seconds.
## Later expressions draw into `image` the same way.

## The concept's eye blue.
const EYE := Color8(0x2a, 0x6c, 0xff)
## Seconds between blinks (each picked between these), and how long the eyes stay shut.
const BLINK_EVERY_S := Vector2(3.0, 5.5)
const BLINK_SHUT_S := 0.14

var image: Image
var size := Vector2i(48, 34)
## Whether the eyes are shut now, and the seconds until the next change.
var shut := false
var _left_s := 0.0
var _rng := RandomNumberGenerator.new()


func _init(face_size := Vector2i(48, 34), seed_value := 7) -> void:
	size = face_size
	_rng.seed = seed_value
	image = Image.create(size.x, size.y, false, Image.FORMAT_RGBA8)
	_left_s = _rng.randf_range(BLINK_EVERY_S.x, BLINK_EVERY_S.y)
	draw()


## Advance the face by `delta` seconds; true when its picture changed (send it again).
func step(delta: float) -> bool:
	_left_s -= delta
	if _left_s > 0.0:
		return false
	shut = not shut
	_left_s = BLINK_SHUT_S if shut else _rng.randf_range(BLINK_EVERY_S.x, BLINK_EVERY_S.y)
	draw()
	return true


## Draw the face as it is now into `image`.
func draw() -> void:
	image.fill(Color(0, 0, 0, 0))
	var mid := Vector2(size.x * 0.5, size.y * 0.5)
	for v in size.y:
		for u in size.x:
			# The concept's frame, in screen cells: x right from the screen's middle, y up from
			# the model's equator (the glass's middle is 2.9 cells over it).
			var x := u + 0.5 - mid.x
			var y := 2.9 + mid.y - (v + 0.5)
			if _eye(absf(x), y):
				image.set_pixel(u, v, EYE)


## Whether the concept's eye lights cell (`ax` = |x|, `y`): columns 6-15 out from the middle,
## rows -5-6, gaps at columns 9 and 12 and rows -2 and 2, corners rounded. Shut, only the middle
## row of blocks.
func _eye(ax: float, y: float) -> bool:
	var col := floori(ax)
	var row := floori(y)
	var u := col + 0.5 - 11.0
	var v := row + 0.5 - 1.0
	if pow(absf(u) / 5.2, 3.0) + pow(absf(v) / 6.15, 3.0) > 1.0:
		return false
	if col == 9 or col == 12 or row == -2 or row == 2:
		return false
	if shut:
		return row >= -1 and row <= 1
	return true
