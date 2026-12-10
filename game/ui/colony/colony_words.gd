extends RefCounted
## **Every word the colony HUD says, in one table** (ORDERS-UI-SHELL), keyed by event and
## reason. It is interim wording in the AI's voice, for Wrysk to rewrite: change it here and
## nothing else moves. The code only ever names keys (`LINES`, `REASONS`, `HINTS`, `VERBS`).
##
## Placeholders: {who} a colonist, {kind} the order's job, {verb} its -ing form, {why} the
## reason's words, {count} targets, {eta} seconds, {target} what was pointed at.

## Colonists have no names yet (a gap for Wrysk): this is how one is called.
const WHO := "colonist {id}"

## One line per log event and mark state.
const LINES := {
	# The AI made an order (a brush stroke or the dev box): with a drone, or at once.
	"made": "Marked {count} for {verb}. A drone is taking the mark out.",
	"made_instant": "Marked {count} for {verb}.",
	# Its drone arrived: the order is open to the colonists.
	"delivered": "The {kind} mark is down. It's open to anyone.",
	"taken": "{who} took the {kind} order.",
	"done": "The {kind} order is done.",
	"cancelled": "I called off the {kind} order.",
	# The four cases Wrysk keeps distinct.
	"not_delivered": "The {kind} mark never landed: {why}.",
	"impossible": "Nobody can work the {kind} order: {why}.",
	"interrupted": "{who} left the {kind} order: {why}.",
	"refused": "{who} won't take the {kind} order: {why}.",
	# A mark's hover line while its drone is still flying (not delivered, en route).
	"en_route": "The {kind} mark is on its way, {eta} s out.",
	# An open order with nothing wrong (its mark's hover line).
	"open": "The {kind} order is open. Nobody has taken it yet.",
	"claimed": "{who} is on the {kind} order.",
	"waiting": "The {kind} order is waiting: {why}.",
	# A colonist's own mark, when its job (not an order) is stuck.
	"colonist_impossible": "{who} is stuck: {why}.",
	# A reply from the sim that will never come (not a refusal: the edit may have applied, and
	# its orders show up if it did).
	"lost_stroke": "I never heard back about that {kind} stroke: {why}. If it took, its marks will show.",
	"lost_ask": "I never heard what can be done there: {why}. Try again.",
	"lost_edit": "I never heard back about that change: {why}. If it took, it will show.",
	# STATIONS-A: a station's post (the hunter's rack's: keep the stores in meat).
	"post_open": "The {kind} is short of meat. Its post is open.",
	"post_taken": "{who} took the {kind} post: {why}.",
	"post_left": "{who} left the {kind} post: {why}.",
	"post_closed": "The {kind} has meat enough. I closed its post.",
	# DIRT-PILE: the covered dirt pile spare dug soil goes to.
	"pile_made": "I set out a covered dirt pile for the spare dirt.",
	"pile_full": "The dirt pile is full.",
	# HUNT-PARTY: a hunt party the rack's holder musters (it won't go alone).
	"party_mustering": "{who} won't hunt alone and is calling a party of {count} at the {kind}.",
	"party_joined": "{who} joined the hunt party at the {kind}.",
	"party_set_off": "The {kind}'s hunt party of {count} set off together.",
	"party_gave_up": "Too few came to the {kind}'s hunt party. {who} let that hunt go.",
	"party_broke": "The {kind}'s hunt party broke up.",
	# LATRINE: where a colonist went to relieve themselves (the sim's relief kinds).
	"relieved_latrine": "{who} used the latrine.",
	"relieved_away": "{who} went off away from camp to relieve themselves.",
	"relieved_here": "{who} had nowhere to go and relieved themselves where they stood.",
	"relieved_accident": "{who} couldn't hold it and went where they stood.",
}

## Reasons by event, by the sim's names (colony crate: Blocked, Interrupt, Refuse, Undelivered).
const REASONS := {
	"impossible": {
		"unreachable": "nobody can reach it",
		"route_not_ready": "the way there isn't worked out yet",
		"no_colonist_free": "nobody is free",
		"claimed_by_another": "someone else holds it",
		"no_store_room": "the stores are full",
		"no_reachable_store": "no store is in reach",
		"missing_materials": "the materials are missing",
		"target_gone": "what it was for is gone",
		"out_of_reach": "it's out of reach",
		"waiting_to_commit": "the ground is still settling",
		"occupied": "something is in the way",
		"flooded": "it's under water",
		"all_resting": "everyone is resting",
		"no_progress": "the work isn't getting anywhere",
	},
	"interrupted": {
		"fled": "ran from danger",
		"ate": "went to eat",
		"slept": "went to sleep",
		"relieved": "went to relieve themselves",
	},
	"refused": {
		"danger": "it's too dangerous for them",
		"hunger": "they're too hungry",
		"tired": "they're too tired",
	},
	"lost": {
		"closed": "the world closed first",
		"replaced": "another world was loaded first",
		"loop_gone": "the sim stopped",
		"no_reply": "no answer came within a minute",
		"unknown": "the answer went missing",
	},
	"post_taken": {
		"only": "nobody else was free",
		"kit": "they still had its kit",
		"practice": "they have the most practice",
		"fighting": "they're the strongest of those free",
		"temperament": "they're the boldest of those free",
		"order": "they were first of equals",
	},
	"post_left": {
		"ate": "went to eat",
		"slept": "went to sleep",
		"gone": "they're gone",
	},
	"not_delivered": {
		"en_route": "the drone is still flying",
		"no_drone_origin": "there's nowhere to send a drone from",
		"no_place": "there's nowhere to lay it",
	},
}

## How a line names a station's kind (STATIONS-A); other kinds read as they are.
const KINDS := {
	"hunters_rack": "hunter's rack",
	"latrine": "latrine",
}

## Short hints at the cursor.
const HINTS := {
	"nothing_here": "Nothing to do with {target} yet.",
	"no_pick": "Point at something first.",
	"refused": "Not marked: {why}.",
	"no_session": "No world is running.",
}

## How a hint names what was pointed at (`jobs_at`'s `target`).
const TARGETS := {
	"stand": "this plant",
	"vine": "this vine",
	"animal": "this animal",
	"ground": "the ground",
	"none": "empty space",
}

## Job verbs: the ring's segment labels, and the {verb} in lines.
const VERBS := {
	"fell": "fell",
	"gather": "gather",
	"hunt": "hunt",
	"dig": "dig",
	"dump": "dump",
	"build": "build",
	"haul": "haul",
	"butcher": "butcher",
	"fetch": "fetch water",
}
const VERBS_ING := {
	"fell": "felling",
	"gather": "gathering",
	"hunt": "hunting",
	"dig": "digging",
	"dump": "dumping",
	"build": "building",
	"haul": "hauling",
	"butcher": "butchering",
	"fetch": "fetching water",
}

## DIRT-PILE: what a colonist is doing at a dirt pile (its row's `doing`), in place of its phase
## on the colonist bar.
const DOING := {
	"piling": "piling dirt",
	"taking": "taking from the pile",
}

## The order card and the colonist bar.
const CARD := {
	"title": "{kind} order {id}",
	"targets": "{count} targets",
	"target": "1 target",
	"dots": "Priority",
	"cancel": "Cancel",
	"state_none": "",
}
const BAR := {
	"job": "{job} · {phase}",
	"hunger": "H",
	"rest": "R",
	"fear": "F",
}
## The tools' rows (round 5: Brush, Plan view, Build, Beacon; Build and Beacon open the plan
## view on their tab, which holds Hunter's rack and Latrine now).
const TOOLS := {
	"brush": "Brush",
	"plan_view": "Plan view",
	"build": "Build",
	"beacon": "Beacon",
	"crafting": "Crafting",
}
## GOAL-LINE: the goal line's chrome label and the five staged goals, by the sim's names
## (Wrysk 2026-12-08, wording S: short, no full stops).
const GOALS := {
	"title": "Goal",
	"store_and_cistern": "Build a store and a cistern",
	"grill": "Build a grill",
	"spears": "Make spears",
	"stocked": "Fill the store and cistern",
	"dry_season": "Survive the dry season",
}
## The colonist rail and table: its title, column heads, and the hint for its shortcut to
## the Colonists page.
const TABLE := {
	"title": "Colonists",
	"id": "ID",
	"job": "Job",
	"doing": "Doing",
	"hunger": "H",
	"rest": "R",
	"fear": "F",
	"page": "Page",
}
## TOP-BAR: the shell's top bar (ui/top_bar.gd), over every world: the day and time, the speed
## buttons, and the dev panel's Full weather line. Interim words: Wrysk sets the real ones.
const TOP_BAR := {
	"pause": "Pause",
	"speed": "{x}×",
	"paused": "Paused",
	"season_before_first": "Wet, before the first dry season · day {in} of {long}",
	"season_dry": "Dry season {n} · day {in} of {long}",
	"season_wet": "Wet season {n} · day {in} of {long}",
	"season_off": "No dry seasons",
	"year": "Year {n} · day {day} of {long}",
	"rain_clear": "Clear",
	"rain": "{rain} {mm} mm/h",
	"air": "{t} °C · RH {rh} %",
	"sky": "Cloud {cloud} % · fog {fog} %",
	"front": "Cold front −{c} °C",
	# DRONE-FEEL: the line under the top bar's row while the camera flies as a drone.
	# DRONE-THIRD: {view} is the view now, one of the two below; C switches them.
	"drone": "Drone camera · {view} · C to switch · V or Home to leave",
	"drone_first": "first person",
	"drone_third": "third person",
}
const HUD := {
	"brush": "Brush",
	"brush_armed": "Brush on",
	"radius": "{r} cells",
	"log_title": "AI log",
	"log_short": "AI",
	"day": "Day {day}",
	"speed": "{x}×",
	"dev_title": "Dev (not the player's interface)",
	"dev_box": "Box: {kind}",
	"dev_box_off": "Box off",
	"dev_spawn": "Spawn 6 colonists here",
	"dev_instant": "Instant delivery",
	"dev_shading": "Plan shading",
	"dev_shading_value": "{pct} %",
	"dev_shading_none": "–",
	"dev_shading_hint": "The solid plan view's share of the volumetric shading, for this session only; the lasting value is in the config ([plan.solid] volumetric_shading).",
	# MODELS-WORLD: the building model switch, one row a subject.
	"dev_models": "Building models",
	"dev_model": "{subject}: {name}",
	"dev_model_none": "{subject}: –",
	"dev_model_hint": "Click for the next candidate model of this building. For this session only; the lasting choice is in the config ([render.buildings]).",
	"dev_model_store": "Store",
	"dev_model_workbench": "Workbench",
	"dev_model_rack": "Hunter's rack",
	"dev_model_latrine": "Latrine",
	"dev_model_beacon": "Beacon",
	"dev_model_grill": "Grill",
}

## PLAN-VIEW: the plan view's words (round 5 option C's, design/ui/round5/index.html `cyC`).
const PLAN := {
	"title": "Plan view",
	"tab_build": "Build",
	"tab_beacons": "Beacons",
	"tab_orders": "Orders",
	"leave": "Leave plan view",
	"buildings": "Buildings",
	"pieces": "Plan pieces",
	"material": "Material",
	"priority": "Priority",
	"radius": "Radius",
	"until": "Until",
	"crew": "Crew",
	"remove": "Remove",
	"cancel": "Cancel",
	"log": "AI",
	# The telemetry (only values the app has).
	"drones": "Drones",
	"drones_out": "{n} out",
	"plan": "Plan",
	"plan_pending": "{n} pieces pending",
	"plan_pending_one": "1 piece pending",
	"time": "Time",
	"time_value": "Day {day} · {time} · {speed}",
	"paused": "Paused",
	# The picked tool's line (the detail frame's head) and the preview's.
	"cells": "{n} cells to build",
	"cells_dig": "{n} cells to dig",
	"click": "Click the ground to place it.",
	"drag": "Drag across the ground.",
	"beacon_new": "Click the ground to place it.",
	"locked": "Locked until crafting.",
	# World tags and the orders' rows.
	"planned": "Planned",
	"building": "{built} of {cells} built",
	"blocked": "Blocked",
	"impossible": "Impossible",
	"refused": "Refused",
	"refused_line": "{who}: {why}.",
	"blocked_line": "{what}: {why}.",
	"beacon": "{kind} beacon",
	"beacon_working": "Working · {taken} of {crew} crew · {done} done",
	"beacon_waiting": "Waiting · {why}",
	"beacon_en_route": "Drone out",
	"beacon_done": "Done · {done} done",
	"piece_fill": "Fill",
	"piece_dig": "Dig",
	"piece_line": "{material}{cells} cells · {done} done",
	"state_open": "open",
	"state_taken": "taken",
	"state_drone": "drone out",
	"state_working": "working",
	"state_waiting": "waiting",
	"state_impossible": "impossible",
	"state_refused": "refused",
	"state_done": "done",
	"tag_beacon": "Radius {radius} · crew {crew}{until}",
	"until_none": "",
	"until_tag": " · until {until}",
}
## PLAN-VIEW: the Build tab's buildings and plan pieces, the Beacons tab's jobs and the Orders
## tab's filters (their rows' names).
const PLAN_TOOLS := {
	"store": "Store",
	"cistern": "Cistern",
	"shelter": "Shelter",
	"rack": "Hunter's rack",
	"latrine": "Latrine",
	"pile": "Dirt pile",
	"bench": "Workbench",
	"wall": "Wall",
	"floor": "Floor",
	"fill": "Fill",
	"door": "Door",
	"dig": "Dig",
	"fell": "Fell",
	"gather": "Gather",
	"hunt": "Hunt",
	"all": "All orders",
	"plans": "Plan pieces",
	"beacons": "Beacons",
	"stuck": "Stuck",
}
## The material arrow's options, by the sim's names (soil for plan fills only: a shelter's walls
## are timber, stone or packed earth).
const MATERIALS := {
	"soil": "Soil",
	"timber": "Timber",
	"stone": "Stone",
	"earth": "Packed earth",
}
## A building's name by the sim's kind.
const BUILDINGS := {
	"store": "Store",
	"cistern": "Cistern",
	"shelter": "Shelter",
	"hunters_rack": "Hunter's rack",
	"latrine": "Latrine",
	"workbench": "Workbench",
	"dirt_pile": "Dirt pile",
	"grill": "Grill",
}
## COLONY-WINDOW: the colony window (ui/colony/colony_window.gd), the centre-screen window with
## the Crafting and Inventory tabs. Round 7's words (design/ui/round7-crafting/, option C, both
## order modes); the rest are interim, for Wrysk to rewrite.
const WINDOW := {
	"tab_crafting": "Crafting",
	"tab_inventory": "Inventory",
	"note_crafting": "every crafting building",
	"note_inventory": "every store",
	"close": "Close",
	"name": "{name} #{id}",
	"not_built": "not built yet",
	"none_crafting": "No crafting buildings yet.",
	"none_stores": "No stores yet.",
	# The picked building's panel.
	"recipes": "Recipes",
	"minutes": "{n} min",
	"make": "Make",
	"order": "Order",
	"keep": "Keep",
	"in_store": "in the store",
	"queue": "Queue",
	"store": "Store",
	"cancel": "Cancel",
	"nothing": "Nothing ordered.",
	"ordered": "Ordered {count} · made {made}",
	"making": "Making {item} {n} · {who}",
	"waiting": "Waiting · {why}",
	"all_made": "All {count} made.",
	"carried": "They are carried to the store.",
	"have": "{have} in the store · making {more} more",
	"kept": "{count} {items} in the store.",
	"kept_more": "More are made when it has fewer.",
	# The crafting list's status lines.
	"st_nothing": "nothing ordered",
	"st_made": "{made} {items} of {count} made",
	"st_all": "all {count} made",
	"st_kept": "{count} in the store",
	"st_more": "making {more} more",
	"st_waiting": "waiting · {why}",
	# The Inventory tab.
	"overview": "Overview",
	"overview_status": "{stores} stores · {held} held",
	"overview_status_one": "1 store · {held} held",
	"store_name": "Store #{id}",
	"store_status": "{held} of {capacity} held",
	"holds": "Holds",
	"empty": "Nothing held.",
	"loose": "With {n} lying loose outside the stores.",
}
## COLONY-WINDOW: why a crafting building waits (its row's `waiting`), round 7's words.
const CRAFT_WAITING := {
	"no_meat": "no raw meat in the store",
	"no_wood": "no wood in the store",
	"no_water": "no water in the cistern",
	"no_stone": "no stone in the store",
	"nobody_free": "nobody is free",
	"store_full": "the store is full",
}
## COLONY-WINDOW: a recipe by its key: its name, one, many.
const RECIPES := {
	"meal": ["Meal", "meal", "meals"],
	"spear": ["Spear", "spear", "spears"],
}
## COLONY-WINDOW: an item's name by the colony's (`Item::name()`); any other reads capitalised.
## Round 7 calls the meat lot raw meat.
const ITEMS := {
	"meat": "Raw meat",
	"scrap metal": "Scrap metal",
}
## COLONY-WINDOW: a recipe input's unit after its amount: [one, many] ("" for a plain count).
const UNITS := {
	"item": ["", ""],
	"l": [" L", " L"],
	"cell": [" cell", " cells"],
	"sheet": [" sheet", " sheets"],
	"piece": [" piece", " pieces"],
}
## A beacon's Until, by job: what it stores and how a finished order reads.
const UNTIL := {
	"none": "No end",
	"stored": "{n} {item} stored",
	"done": "{n} {verb}",
	"fell": ["wood", "felled"],
	"gather": ["fruit", "gathered"],
	"hunt": ["meat", "hunted"],
}


static func who(id: int) -> String:
	return WHO.format({"id": id})


## The words for `reason` under `event`; an unknown reason reads as its own name.
static func reason(event: String, name: String) -> String:
	var table: Dictionary = REASONS.get(event, {})
	return table.get(name, name.replace("_", " "))


static func verb(kind: String) -> String:
	return VERBS.get(kind, kind)


static func verb_ing(kind: String) -> String:
	return VERBS_ING.get(kind, kind)


## The line for log entry or mark state `e` (`key`, `reason`, `kind`, `colonist`, `count`,
## `eta_s`).
static func line(e: Dictionary) -> String:
	var key: String = e.get("key", "")
	var template: String = LINES.get(key, key)
	var colonist := int(e.get("colonist", -1))
	return template.format({
		"who": who(colonist) if colonist >= 0 else "Someone",
		"kind": KINDS.get(str(e.get("kind", "")), str(e.get("kind", ""))),
		"verb": verb_ing(str(e.get("kind", ""))),
		"why": reason(_reason_table(key), str(e.get("reason", ""))),
		"count": int(e.get("count", 0)),
		"eta": "%.0f" % maxf(float(e.get("eta_s", 0.0)), 0.0),
	})


static func hint(key: String, fields := {}) -> String:
	return String(HINTS.get(key, key)).format(fields)


static func _reason_table(key: String) -> String:
	if key.begins_with("lost_"):
		return "lost"
	return "impossible" if key in ["colonist_impossible", "waiting"] else key
