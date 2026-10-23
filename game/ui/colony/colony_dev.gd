extends RefCounted
## **Dev only, not the player's interface** (ORDERS-UI-SHELL): payloads for the dev menu's
## box tool on today's `designate` (dig, dump; blueprint by a click), spawning colonists and
## the priority and cancel edits the order card sends. Pure functions, so the tests check
## them against the fixtures (`drags.json` maps two picked cells to `designate`).

## free_pick's `face` index (0 −z front, 1 +y top, 2 +z back, 3 −x, 4 +x, 5 −y bottom) as
## the axis unit normal `designate` and `blueprint` take.
const FACES := [[0, 0, -1], [0, 1, 0], [0, 0, 1], [-1, 0, 0], [1, 0, 0], [0, -1, 0]]


static func face_normal(index: int) -> Array:
	return FACES[index] if index >= 0 and index < FACES.size() else [0, 1, 0]


## `designate` for the box from cell `a` to cell `b` (either order) on a ring `width` cells
## round: x the short way round as [start, length], y and z as [min, max].
static func box_payload(kind: String, a: Array, b: Array, layer: String, face: Array, width: int) -> Dictionary:
	var dx := posmod(int(b[0]) - int(a[0]), width)
	var start := int(a[0])
	var length := dx + 1
	if dx > width / 2:
		start = int(b[0])
		length = width - dx + 1
	return {"colony": {"op": "designate", "kind": kind,
		"box": {"x": [start, length], "y": [mini(a[1], b[1]), maxi(a[1], b[1])], "z": [mini(a[2], b[2]), maxi(a[2], b[2])]},
		"layer": layer, "face": face}}


static func blueprint_payload(kind: String, at: Array, face: Array) -> Dictionary:
	return {"colony": {"op": "blueprint", "kind": kind, "at": at, "face": face}}


## A landing near `at`, metres: `n` colonists, or (`n` 0) the sim's landing party knob
## (`fauna.settlement.landing.party`, LANDING-PROVISIONS), with their store and provisions.
static func spawn_payload(at: Array, n: int = 0) -> Dictionary:
	if n <= 0:
		return {"colony": {"op": "spawn", "at": at}}
	return {"colony": {"op": "spawn", "at": at, "n": n}}


static func priority_payload(id: int, dots: int) -> Dictionary:
	return {"colony": {"op": "priority", "id": id, "dots": dots}}


static func cancel_payload(id: int) -> Dictionary:
	return {"colony": {"op": "cancel", "id": id}}
