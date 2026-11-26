extends RefCounted
## **The colony HUD's input bindings, all in this one table** (ORDERS-UI-SHELL). Interim:
## Wrysk sets the real ones. Every key or button the HUD reads comes from `KEYS` / `MOUSE`
## here; `ROWS` is the same table in words, for the report and a future key-hints strip.
##
## Fixed by the brief (2026-10-22): B or the HUD button arms the brush; armed, a left press
## starts a stroke, a drag paints and the release commits; [ and ] (and Shift + wheel) size
## the brush; the wheel still zooms and right or middle drag still orbits; Esc, or a right
## click without a drag, disarms; unarmed, a left drag pans and a click inspects.

## PLAN-VIEW: the plan view's tools' keys, by tab (round 5's proposed keys: buildings 1-5,
## plan pieces by letter, beacons F, G, H). W and D also pan the camera, as they do outside.
const PLAN_KEYS := {
	"build": {"store": KEY_1, "shelter": KEY_2, "rack": KEY_3, "latrine": KEY_4, "pile": KEY_5,
		"wall": KEY_W, "floor": KEY_F, "fill": KEY_G, "door": KEY_D, "dig": KEY_X},
	"beacons": {"fell": KEY_F, "gather": KEY_G, "hunt": KEY_H},
}

## Keys (physical keycodes).
const KEYS := {
	# Arms or disarms the brush. In colony mode this takes B from the free camera's falling-
	# water toggle (world_view.gd STREAM_KEY), which keeps B outside colony mode.
	"arm": [KEY_B],
	# PLAN-VIEW: Tab opens and leaves the plan view; 1 and 2 open it on Build and Beacons
	# (round 5's proposed keys, the HUD rows' keycaps).
	"plan_view": [KEY_TAB],
	"build": [KEY_1],
	"beacon": [KEY_2],
	# Opens or folds the AI log (the mockup's proposal, L; Wrysk hasn't chosen the key).
	"log": [KEY_L],
	"size_down": [KEY_BRACKETLEFT],
	"size_up": [KEY_BRACKETRIGHT],
	# More or fewer priority dots on the order under the pointer (or the open order card).
	"dots_up": [KEY_EQUAL, KEY_KP_ADD],
	"dots_down": [KEY_MINUS, KEY_KP_SUBTRACT],
	# Esc is the shell's (main.gd shell_menu): it disarms or closes the ring first.
	"disarm": [KEY_ESCAPE],
	# Dev only.
	"dev_menu": [KEY_F4],
	"dev_colony_mode": [KEY_F5],
}

## Mouse: what each button does while armed or unarmed (read by colony_hud.gd).
const MOUSE := {
	"paint": MOUSE_BUTTON_LEFT,
	"disarm_click": MOUSE_BUTTON_RIGHT,
	# With Shift held, the wheel sizes the brush (armed only); without, it zooms.
	"size_wheel_modifier": KEY_SHIFT,
}

## A press that moves less than this before release is a click (world_view.gd's slop).
const CLICK_SLOP_PX := 5.0

## The brush's radius, in cells: its start, the smallest and the largest.
const RADIUS_START := 1
const RADIUS_MIN := 0
const RADIUS_MAX := 12

## The table in words: [input, when, what].
const ROWS := [
	["B, or the HUD's Brush button", "colony mode", "arm / disarm the brush"],
	["left press", "armed", "start a stroke (asks jobs_at; one job paints, several open the ring)"],
	["left drag", "armed", "paint; in the ring, move out through a segment to pick its job"],
	["left release", "armed", "commit the stroke (sends paint); inside the ring, cancel"],
	["[ / ]", "armed or not", "brush radius one cell smaller / larger"],
	["Shift + wheel", "armed", "brush radius"],
	["wheel", "always", "zoom (unchanged)"],
	["right or middle drag", "always", "orbit (unchanged)"],
	["right click (no drag)", "armed", "disarm"],
	["Esc", "armed / ring open", "close the ring, else disarm (then the shell's Esc as before)"],
	["left drag / click", "unarmed", "pan / inspect (unchanged); a click on an order mark pins its card"],
	["hover an order mark", "always", "its line, and its order card"],
	["+ / -", "pointer on an order mark or card", "one more / fewer priority dot"],
	["Tab, or the HUD's Plan view row", "colony mode", "open / leave the plan view"],
	["1 / 2, or the HUD's Build / Beacon row", "colony mode", "open the plan view on Build / Beacons"],
	["1-5, W F G D X", "plan view, Build", "arm a building or plan piece (again: let it go)"],
	["F G H", "plan view, Beacons", "arm a fell, gather or hunt beacon"],
	["left click / drag", "plan view, a tool armed", "place it (a plan piece: drag a box)"],
	["+ / -", "plan view", "the picked tool's, beacon's or order's priority dots"],
	["Esc, right click", "plan view", "let the tool go, else unpick, else leave the plan view"],
	["L, or a click on the log's line", "colony mode", "open / fold the AI log"],
	["a click on a rail row, a colonist's log line, or the colonist in the world", "colony mode", "follow it and slide the rail out to the full table; Esc folds it"],
	["F4", "colony mode", "dev menu (box tool, spawn, instant delivery)"],
	["F5", "any world", "dev: colony mode on / off"],
]


static func is_key(action: String, event: InputEventKey) -> bool:
	return event.physical_keycode in KEYS.get(action, [])


## How `action`'s first key reads in a keycap ("B", "3", "L", "+").
static func key_label(action: String) -> String:
	var keys: Array = KEYS.get(action, [])
	if keys.is_empty():
		return ""
	match int(keys[0]):
		KEY_EQUAL, KEY_KP_ADD:
			return "+"
		KEY_MINUS, KEY_KP_SUBTRACT:
			return "-"
	return OS.get_keycode_string(int(keys[0]))
