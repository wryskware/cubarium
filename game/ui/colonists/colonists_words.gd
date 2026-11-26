extends RefCounted
## **The Colonists page's words** (MENU-TABS), in one table: interim wording, as round 5's
## Colonists page A writes it (design/ui/round5/index.html `WHY`, `ORD`, `CARRY`). Reasons and
## a colonist's name come from the colony HUD's table (ui/colony/colony_words.gd), so the two
## always say the same thing.

const Words := preload("res://ui/colony/colony_words.gd")

const PAGE := {
	"kicker": "Colony",
	"count": "{n} colonists",
	"count_one": "1 colonist",
	"detail": "Colonist",
	"none": "No colonist picked",
	"order": "Order",
	"carrying": "Carrying",
	"needs": "Needs",
	"last_went": "Last went",
	"log": "From the AI log",
	"follow": "Follow",
	"empty": "-",
}

## The table's column heads.
const HEAD := {
	"id": "ID",
	"doing": "Doing",
	"order": "Order",
	"carrying": "Carrying",
	"hunger": "H",
	"rest": "R",
	"fear": "F",
	"status": "Status",
}

## A colonist's status cell: the newest trouble its row's mark stands for.
const STATUS := {
	"refused": "won't take {kind} {order}: {why}",
	"interrupted": "left {kind} {order}: {why}",
	"colonist_impossible": "stuck: {why}",
}

## Its order: the table's short form and the detail's long one.
const ORDER_SHORT := "{Kind} {id}"
const ORDER_LONG := "{Kind} order {id}"
## What it carries: the item and how many.
const CARRY := "{Item} {n}"
## Its last relief: how it went and the time of day (and the day when it was not today).
const RELIEF := "{how} · {time}"
const RELIEF_DAY := "{how} · day {day} {time}"
const RELIEF_HOW := {
	"latrine": "latrine",
	"away": "away from camp",
	"here": "where they stood",
	"accident": "an accident",
}


## The status cell for entry `e` (Log.colonist_entry's), "" for none.
static func status(e: Dictionary) -> String:
	var key: String = e.get("key", "")
	if not STATUS.has(key):
		return ""
	var event := "impossible" if key == "colonist_impossible" else key
	var order := int(e.get("designation", -1))
	return String(STATUS[key]).format({
		"kind": Words.verb(str(e.get("kind", ""))),
		"order": str(order) if order >= 0 else "",
		"why": Words.reason(event, str(e.get("reason", ""))),
	}).replace("  ", " ").replace(" :", ":")


static func order(kind: String, id: int, long := false) -> String:
	return (ORDER_LONG if long else ORDER_SHORT).format({"Kind": kind.replace("_", " ").capitalize(), "id": id})


## What a colonist carries: `{item, items}` (the colony reply's StockRow), "" for nothing.
static func carry(c) -> String:
	if not (c is Dictionary):
		return ""
	var n := float(c.get("items", 0.0))
	var count := ("%.1f" % n) if n > 0.0 and n < 1.0 else str(roundi(n))
	return CARRY.format({"Item": str(c.get("item", "")).capitalize(), "n": count})


static func colonist_count(n: int) -> String:
	return PAGE["count_one"] if n == 1 else String(PAGE["count"]).format({"n": n})
