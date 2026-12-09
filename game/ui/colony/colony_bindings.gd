extends RefCounted
## **The colony HUD's input bindings, all in this one table** (ORDERS-UI-SHELL). Interim:
## Wrysk sets the real ones. Every key or button the HUD reads comes from `KEYS` / `MOUSE`
## here; `ROWS` is the same table in words, for the report and a future key-hints strip.
##
## Fixed by the brief (2026-10-22): B or the HUD button arms the brush; armed, a left press
## starts a stroke, a drag paints and the release commits; [ and ] (and Shift + wheel) size
## the brush; the wheel still zooms and right or middle drag still orbits; Esc, or a right
## click without a drag, disarms; unarmed, a left drag pans and a click inspects.

## PLAN-VIEW: numbers arm tools by tab. W and D keep their camera pan and G opens the Field guide.
const PLAN_KEYS := {
	"build": {"store": KEY_1, "shelter": KEY_2, "rack": KEY_3, "latrine": KEY_4, "pile": KEY_5,
		"wall": KEY_6, "floor": KEY_7, "fill": KEY_8, "door": KEY_9, "dig": KEY_0},
	"beacons": {"fell": KEY_1, "gather": KEY_2, "hunt": KEY_3},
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
	# COLONY-WINDOW: opens or closes the colony window (Crafting and Inventory), round 7's
	# proposed key (after Build 1 and Beacon 2); the HUD's Crafting row's keycap.
	"colony_window": [KEY_3],
	# Opens or folds the AI log (the mockup's proposal, L; Wrysk hasn't chosen the key).
	"log": [KEY_L],
	"size_down": [KEY_BRACKETLEFT],
	"size_up": [KEY_BRACKETRIGHT],
	# More or fewer priority dots on the order under the pointer (or the open order card).
	"dots_up": [KEY_EQUAL, KEY_KP_ADD],
	"dots_down": [KEY_MINUS, KEY_KP_SUBTRACT],
	# Esc is the shell's (main.gd shell_menu): it disarms or closes the ring first.
	"disarm": [KEY_ESCAPE],
	# Dev only. No F keys (Wrysk 2026-11-26, design/ui/design-language.md, "Layout notes"): the backquote
	# opens the dev menu, Shift + backquote toggles dev colony mode (SHIFT tells them apart).
	"dev_menu": [KEY_QUOTELEFT],
	"dev_colony_mode": [KEY_QUOTELEFT],
}

## Actions that share a key with another and differ by Shift: true needs Shift held, false
## needs it up. Every other action ignores Shift.
const SHIFT := {"dev_menu": false, "dev_colony_mode": true}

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
	["1–5, 6–9 and 0", "plan view, Build", "arm a building or plan piece (again: let it go)"],
	["1 / 2 / 3", "plan view, Beacons", "arm a fell, gather or hunt beacon"],
	["left click / drag", "plan view, a tool armed", "place it (a plan piece: drag a box)"],
	["+ / -", "plan view", "the picked tool's, beacon's or order's priority dots"],
	["Esc, right click", "plan view", "let the tool go, else unpick, else leave the plan view"],
	["3, or the HUD's Crafting row", "colony mode", "open / close the colony window (Crafting and Inventory tabs)"],
	["left click on a crafting building or a store", "colony mode, no animal under it", "open the colony window on its panel"],
	["Esc, or the window's Close", "colony window open", "close it"],
	["L, or a click on the log's line", "colony mode", "open / fold the AI log"],
	["a click on a rail row, a colonist's log line, or the colonist in the world", "colony mode", "follow it and slide the rail out to the full table; Esc folds it"],
	["` (backquote)", "colony mode", "dev menu (box tool, spawn, instant delivery)"],
	["Shift + ` (backquote)", "any world", "dev: colony mode on / off"],
]


static func is_key(action: String, event: InputEventKey) -> bool:
	if SHIFT.has(action) and event.shift_pressed != SHIFT[action]:
		return false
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
		KEY_QUOTELEFT:
			return "`"
	return OS.get_keycode_string(int(keys[0]))
