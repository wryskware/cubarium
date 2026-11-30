@tool
extends NeonButton
## One row of the Colonists page's table (colonist_page_row.tscn): id, what it is doing, its
## order, what it carries, its three needs and its status (the mark and the newest trouble's
## words). The look is the scene's; the page fills it with `fill`.

const Words := preload("res://ui/colony/colony_words.gd")
const PageWords := preload("res://ui/colonists/colonists_words.gd")
const Log := preload("res://ui/colony/colony_log.gd")

var colonist := -1


## Fill from colonist row `c` (the colony reply's) with `orders` (designation id -> its row).
func fill(c: Dictionary, orders: Dictionary) -> void:
	colonist = int(c.get("id", -1))
	var content := $Content
	content.get_node("Id").text = str(colonist)
	content.get_node("Doing").text = doing(c)
	var o := order_of(colonist, orders)
	content.get_node("Order").text = PageWords.order(str(o["kind"]), int(o["id"])) if not o.is_empty() else PageWords.PAGE["empty"]
	var carried := PageWords.carry(c.get("carry"))
	content.get_node("Carrying").text = carried if carried != "" else PageWords.PAGE["empty"]
	for need in ["hunger", "rest", "fear"]:
		content.get_node(need.capitalize()).set("value", clampf(float(c.get(need, 0.0)), 0.0, 1.0))
	var e := Log.colonist_entry(c, orders)
	(content.get_node("Status/Mark") as NeonMark).kind = NeonMark.kind_of(Log.colonist_state(c))
	content.get_node("Status/Why").text = PageWords.status(e)


## "job · phase" as the HUD's full table writes it (a dirt pile's doing stands for the phase).
static func doing(c: Dictionary) -> String:
	var job := str(c.get("job", "")).replace("_", " ")
	var phase := str(c.get("phase", "")).replace("_", " ")
	if c.get("doing") != null:
		phase = Words.DOING.get(str(c["doing"]), str(c["doing"]))
	if phase == "":
		return job
	return Words.BAR["job"].format({"job": job, "phase": phase})


## The order colonist `id` is working: the designation it holds; {} for none.
static func order_of(id: int, orders: Dictionary) -> Dictionary:
	for d in orders.values():
		if d.get("by") != null and int(d["by"]) == id and str(d.get("status", "")) != "done":
			return d
	return {}
