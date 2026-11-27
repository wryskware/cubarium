extends Control
## **The Populations tab** (MENU-TABS; Wrysk's pick of 2026-11-26, round 5's Populations D,
## "the Populations tab is a table with a detail panel": design/ui/design-language.md). The
## tabbed page's second tab. Left, every species as a row under a fixed header, Animals then
## Plants: its colour, name, count now, change over the span and a small bar chart on its own
## scale; one span for the page (6 h, 1 day, 10 days of game time); the list scrolls. Right,
## the picked species: its role and name, the count large with adults and juveniles, a tall
## count chart over the span, born today, died today with causes, what it eats most and what
## eats it. No chart ever puts several species on one scale. The look is populations_page.tscn
## (rows: population_row.tscn); this script fills it. Without a shell (the editor, a picture)
## it keeps the sample page. Not built (a proposal on the mockup): sorting by a column.
##
## Where each part comes from:
## - the species, their order, colours, names and kickers: game/data/field_guide.md (the field
##   guide's notes; its swatches are design/art-direction/species-colours-2026-09-24.md's); a
##   kind the census reports that the guide has no entry for gets a row after the guide's in
##   its group, under its census name in plain words with the theme's quiet colour, its role
##   as its kicker (colonists excepted: they have their own tab);
## - counts now, adults and juveniles: `query("populations")`, as the field guide counts them;
## - the charts and the change: `query("counts")` (every species' count every five game minutes
##   over ten game days, kept by the session since the world was opened; empty bars before);
## - born and died today, eats most: the same reply's `today` (life events of today's game day;
##   animals only: plants have none); eats most is the prey it killed most today, else the food
##   class it ate most;
## - eaten by: `query("guide")` (the running world's config): the hunters that take an animal,
##   the animals whose diet takes a plant.
## It asks the session about once a second, only while shown; none of those reads waits on the
## sim.

const FieldGuide := preload("res://ui/field_guide/field_guide.gd")
const ROW := preload("res://ui/populations/population_row.tscn")
const NOTES := "res://data/field_guide.md"
const REFRESH_S := 1.0
## The spans, as fractions of a game day, and their words.
const SPANS := [0.25, 1.0, 10.0]
const SPAN_WORDS := ["6 h", "1 day", "10 days"]
const SPAN_HEAD := "Last {span}"
const SPAN_START := "-{span}"
## Bars in a row's small chart and in the detail's tall one (round 5's 30 and 72).
const ROW_BARS := 30
const DETAIL_BARS := 72
## Died today's causes (the sim's names); a killing reads "killed by" and the killers' name.
const CAUSES := {"aged": "old age", "starved": "starved", "drowned": "drowned", "desiccated": "dried out",
	"fell": "fell", "groomed": "groomed", "unknown": "unknown"}
const KILLED_BY := "killed by {names}"
const DIED := "{n} · {causes}"

## The shell (main.gd); null in the editor or a bare picture, which keeps the sample page.
var shell: Node
## The field guide's notes, in its order.
var notes: Array = []
## The picked species' id (the sim's name).
var selected := ""
## The span: an index into SPANS.
var span := 1

var _rows := {}  # species id -> row
var _populations := {}
var _guide := {}  # species id -> the guide query's entry
var _index := {}  # species id -> index in a count sample
var _species: Array = []  # the newest counts reply's species, in sample order
var _samples: Array = []
var _extra: Array = []  # notes made for census kinds the field guide has no entry for
var _group := ButtonGroup.new()
var _today := {}
var _day_length := 86400.0
var _generation := -1
var _refresh_left := 0.0

@onready var _span_buttons: Array = [
	$Columns/List/Stack/TopMargin/Top/Span/Span6h,
	$Columns/List/Stack/TopMargin/Top/Span/Span1d,
	$Columns/List/Stack/TopMargin/Top/Span/Span10d,
]
@onready var _head_chart: Label = $Columns/List/Stack/HeadMargin/Head/Chart
@onready var _fade: Control = $Columns/List/Stack/ListFade
@onready var _scroll: ScrollContainer = $Columns/List/Stack/ListFade/ListScroll
@onready var _list: Control = $Columns/List/Stack/ListFade/ListScroll/Rows
@onready var _animal_rows: VBoxContainer = _list.get_node("AnimalsMargin/AnimalRows")
@onready var _plant_rows: VBoxContainer = _list.get_node("PlantsMargin/PlantRows")
@onready var _detail: Control = $Columns/Detail/Stack
@onready var _bars: Control = _detail.get_node("ChartBox/Margin/Stack/Bars")
@onready var _facts: GridContainer = _detail.get_node("Facts")


func _ready() -> void:
	for i in _span_buttons.size():
		_span_buttons[i].pressed.connect(set_span.bind(i))
	get_viewport().gui_focus_changed.connect(_on_focus_changed)
	if shell == null:
		return
	visible = false
	notes = FieldGuide.read_notes(NOTES)
	_build_rows()


func _session():
	return shell.session if shell != null else null


# --- The list -----------------------------------------------------------------------------

func _build_rows() -> void:
	for box in [_animal_rows, _plant_rows]:
		for c in box.get_children():
			box.remove_child(c)
			c.queue_free()
	_rows.clear()
	_extra.clear()
	for n in notes:
		_add_row(n)
	_count_groups()


func _add_row(n: Dictionary) -> void:
	var r = ROW.instantiate()
	r.name = String(n.get("id", "")).replace("-", "_")
	r.title = n["name"]
	r.swatch = n["colour"]
	r.species = n.get("id", "")
	r.button_group = _group
	r.pressed.connect(select.bind(r.species))
	(_animal_rows if n["animal"] else _plant_rows).add_child(r)
	_rows[r.species] = r


func _count_groups() -> void:
	_list.get_node("AnimalsHeader/Row/Count").text = str(_animal_rows.get_child_count())
	_list.get_node("PlantsHeader/Row/Count").text = str(_plant_rows.get_child_count())


## A row for every kind the census reports that has none yet (colonists excepted), from what
## the census says of it: its name in plain words, its role, the theme's quiet colour.
func _add_census_rows() -> void:
	var added := false
	for group in [["animals", true], ["plants", false]]:
		for e in _populations.get(group[0], []):
			if not (e is Dictionary):
				continue
			var id := str(e.get("species", ""))
			if id == "" or id == "colonist" or _rows.has(id):
				continue
			var n := {"id": id, "name": plain_name(str(e.get("label", id))), "animal": group[1],
				"kind": "Animal" if group[1] else "Plant", "kicker": str(e.get("role", "")).replace("_", " "),
				"colour": _quiet_colour(), "census_only": true}
			_extra.append(n)
			_add_row(n)
			added = true
	if added:
		_count_groups()


## A census name in plain words: "tree_guard" reads "Tree guard".
static func plain_name(id: String) -> String:
	var words := id.replace("_", " ").replace("-", " ").strip_edges()
	return words.substr(0, 1).to_upper() + words.substr(1) if words != "" else id


func _quiet_colour() -> Color:
	if has_theme_color(&"quiet", &"NeonMark"):
		return get_theme_color(&"quiet", &"NeonMark")
	return FieldGuide.LABEL_COLOUR


func _note(id: String) -> Dictionary:
	for n in notes:
		if n.get("id", "") == id:
			return n
	for n in _extra:
		if n.get("id", "") == id:
			return n
	return {}


func row(id: String) -> BaseButton:
	return _rows.get(id)


# --- Opening and refreshing -----------------------------------------------------------------

## Show the page on the picked species (the first, the first time), its row focused.
func open() -> void:
	visible = true
	_generation = -1
	_refresh()
	if selected == "" and not notes.is_empty():
		selected = notes[0].get("id", "")
	select(selected)
	var r = _rows.get(selected)
	if r != null and r.is_visible_in_tree():
		r.grab_focus()


func close() -> void:
	visible = false


func _process(delta: float) -> void:
	if not visible or shell == null:
		return
	_refresh_left -= delta
	if _refresh_left <= 0.0:
		_refresh()


## The page's span: 0 6 h, 1 a day, 2 ten days.
func set_span(i: int) -> void:
	span = clampi(i, 0, SPANS.size() - 1)
	for j in _span_buttons.size():
		_span_buttons[j].set_pressed_no_signal(j == span)
		_span_buttons[j].queue_redraw()
	_head_chart.text = SPAN_HEAD.format({"span": SPAN_WORDS[span]})
	_detail.get_node("ChartBox/Margin/Stack/Axis/Start").text = SPAN_START.format({"span": SPAN_WORDS[span]})
	_show_rows()
	_show_detail()


func _refresh() -> void:
	_refresh_left = REFRESH_S
	var s = _session()
	if s == null:
		return
	var st: Dictionary = s.status()
	var gen: int = st.get("generation", 0)
	if gen != _generation:
		_generation = gen
		_samples = []
		_guide.clear()
	if _guide.is_empty():
		_load_guide(s)
	var pops = s.query("populations", null)
	_populations = pops if pops is Dictionary else {}
	_add_census_rows()
	var c = s.query("counts", {"since": int(_samples[-1]["tick"])} if not _samples.is_empty() else null)
	if c is Dictionary and not _samples.is_empty() and c.get("species", []) != _species:
		# A kind joined the series: the samples held are in the old order, so read them again.
		_samples = []
		c = s.query("counts", null)
	take_counts(c)
	_show_rows()
	_show_detail()


func _load_guide(s) -> void:
	var g = s.query("guide", null)
	if g is Dictionary:
		for e in g.get("animals", []) + g.get("plants", []):
			_guide[e["name"]] = e


## A `counts` reply: its new samples join the series (ten game days of them kept), and its
## today replaces the last.
func take_counts(c) -> void:
	if not (c is Dictionary):
		return
	_day_length = float(c.get("day_length_s", 86400.0))
	var species: Array = c.get("species", [])
	_species = species
	_index.clear()
	for i in species.size():
		_index[str(species[i])] = i
	var fresh: Array = c.get("samples", [])
	if not fresh.is_empty() and not _samples.is_empty() and float(fresh[0].get("sim_s", 0.0)) < float(_samples[-1].get("sim_s", 0.0)):
		_samples = []
	_samples.append_array(fresh)
	var keep := _day_length * float(SPANS[-1]) + 600.0
	if not _samples.is_empty():
		var now := float(_samples[-1].get("sim_s", 0.0))
		while not _samples.is_empty() and float(_samples[0].get("sim_s", 0.0)) < now - keep:
			_samples.pop_front()
	var t = c.get("today")
	_today = t if t is Dictionary else {}


## The live count of species `id`: {count, sub}, as the field guide counts it.
func live(id: String) -> Dictionary:
	for a in _populations.get("animals", []):
		if a.get("species", "") == id:
			var young: int = int(a.get("juveniles", 0)) + int(a.get("pups", 0)) + int(a.get("riders", 0))
			var adults: int = int(a.get("adults", 0))
			return {"count": adults + young, "sub": "%s · %s" % [_plural(adults, "adult"), _plural(young, "juvenile")]}
	for p in _populations.get("plants", []):
		if p.get("species", "") == id:
			var n: int = int(p.get("stands", 0))
			var stages: Array = p.get("stages", [])
			if not stages.is_empty():
				var parts := PackedStringArray()
				for i in range(stages.size() - 1, -1, -1):
					var count := int(stages[i])
					if i == stages.size() - 1:
						parts.append("%d mature" % count)
					elif i == 0:
						parts.append(_plural(count, "seedling"))
					else:
						parts.append(_plural(count, "sapling" if id == "vaulttree" else "juvenile"))
				return {"count": n, "sub": " · ".join(parts)}
			return {"count": n, "sub": _plural(n, "stand")}
	if id == "latticevine":
		var v: Dictionary = _populations.get("vines", {})
		var n: int = int(v.get("vines", 0))
		return {"count": n, "sub": "%s · %s" % [_plural(n, "vine"), _plural(int(v.get("faces", 0)), "face")]}
	return {"count": 0, "sub": ""}


static func _plural(n: int, word: String) -> String:
	return "%d %s" % [n, word if n == 1 else word + "s"]


## Species `id`'s count over the span in `n` bars, oldest first: each bar the count at the end of
## its slice of the span, a slice with no sample carrying the one before; -1 (drawn empty) where
## the series doesn't reach (before the world was opened, or a species it doesn't count).
func bar_values(id: String, n: int) -> PackedFloat32Array:
	var out := PackedFloat32Array()
	out.resize(n)
	out.fill(-1.0)
	var i: int = _index.get(id, -1)
	if _samples.is_empty() or i < 0:
		return out
	var window := _day_length * float(SPANS[span])
	var now := float(_samples[-1].get("sim_s", 0.0))
	var step := window / n
	for smp in _samples:
		var age := now - float(smp.get("sim_s", 0.0))
		if age < 0.0 or age >= window:
			continue
		var v = _count_in(smp, i)
		if v == null:
			continue
		# samples come oldest first: the newest in a slice wins
		out[n - 1 - int(floorf(age / step))] = float(v)
	var seen := false
	for b in n:
		if out[b] >= 0.0:
			seen = true
		elif seen:
			out[b] = out[b - 1]
	return out


## The change over the span: the count now less the oldest count the span holds; null without
## a series.
func change(id: String):
	var i: int = _index.get(id, -1)
	if _samples.is_empty() or i < 0:
		return null
	var window := _day_length * float(SPANS[span])
	var now := float(_samples[-1].get("sim_s", 0.0))
	for smp in _samples:
		var v = _count_in(smp, i)
		if v != null and now - float(smp.get("sim_s", 0.0)) <= window:
			return int(live(id)["count"]) - int(v)
	return null


## Sample `smp`'s count at index `i`; null where the census didn't report the kind then.
static func _count_in(smp: Dictionary, i: int):
	var counts: Array = smp.get("counts", [])
	return counts[i] if i < counts.size() else null


func _show_rows() -> void:
	for id in _rows:
		var r = _rows.get(id)
		if r == null:
			continue
		r.count = str(live(id)["count"])
		var d = change(id)
		r.has_change = d != null
		r.change = int(d) if d != null else 0
		r.set_series(bar_values(id, ROW_BARS))


# --- The detail -----------------------------------------------------------------------------

## Show species `id`'s detail, its row selected.
func select(id: String) -> void:
	var n := _note(id)
	if n.is_empty():
		return
	selected = id
	var r = _rows.get(id)
	if r != null and not r.button_pressed:
		r.set_pressed_no_signal(true)
		for o in _rows.values():
			o.queue_redraw()
	_show_detail()


func _show_detail() -> void:
	var n := _note(selected)
	if n.is_empty() or shell == null:
		return
	var kicker := str(n.get("kicker", ""))
	_detail.get_node("Head/Who/Kicker").text = "%s · %s" % [n.get("kind", ""), kicker] if kicker != "" else str(n.get("kind", ""))
	_detail.get_node("Head/Who/Name").title = n["name"]
	var l := live(selected)
	_detail.get_node("Head/Live/Count").text = str(l["count"])
	_detail.get_node("Head/Live/Stages").text = l["sub"]
	var vals := bar_values(selected, DETAIL_BARS)
	var top := 0.0
	for v in vals:
		top = maxf(top, v)
	_bars.baseline = 0.0
	_bars.px_per_unit = _bars.custom_minimum_size.y / top if top > 0.0 else 1.0
	_bars.values = vals
	var animal: bool = n["animal"]
	var today_known := animal and not _today.is_empty()
	_fact("Born", str(int(_today.get("born", {}).get(selected, 0))) if today_known else "")
	_fact("Died", died_text(_today.get("died", {}).get(selected, {})) if today_known else "")
	_fact("Eats", eats_most(selected) if animal else "")
	_fact("Eaten", eaten_by(selected))


## A fact row: shown with `value`, hidden without one.
func _fact(row: String, value: String) -> void:
	_facts.get_node(row + "LabelCell").visible = value != ""
	_facts.get_node(row + "Cell").visible = value != ""
	_facts.get_node(row + "Cell/Value").text = value


## Died today: the total, then each cause with its count, most first ("2 · 1 old age, 1
## starved"); "0" for none.
func died_text(causes) -> String:
	if not (causes is Dictionary) or causes.is_empty():
		return "0"
	var keys: Array = causes.keys()
	keys.sort_custom(func(a, b): return int(causes[a]) > int(causes[b]) or (int(causes[a]) == int(causes[b]) and str(a) < str(b)))
	var total := 0
	var parts := PackedStringArray()
	for k in keys:
		total += int(causes[k])
		parts.append("%d %s" % [int(causes[k]), cause_words(str(k))])
	return DIED.format({"n": total, "causes": ", ".join(parts)})


func cause_words(cause: String) -> String:
	if cause.begins_with("killed_by_"):
		return KILLED_BY.format({"names": _plural_name(cause.substr(10)).to_lower()})
	return CAUSES.get(cause, cause.replace("_", " "))


func _plural_name(id: String) -> String:
	var n := _note(id)
	return (n.get("name", id) + "s") if not n.is_empty() else id


## What species `id` ate most today: the prey it killed most, else the food class it ate the
## most of; "" when it ate nothing today.
func eats_most(id: String) -> String:
	var kills = _today.get("kills", {}).get(id, {})
	if kills is Dictionary and not kills.is_empty():
		return _plural_name(_top(kills))
	var meals = _today.get("meals", {}).get(id, {})
	if meals is Dictionary and not meals.is_empty():
		var food := _top(meals)
		return FieldGuide.FOODS.get(food, food.capitalize())
	return ""


static func _top(d: Dictionary) -> String:
	var best := ""
	for k in d:
		if best == "" or float(d[k]) > float(d[best]) or (float(d[k]) == float(d[best]) and str(k) < best):
			best = str(k)
	return best


## What eats species `id` in the running world's config: the hunters that take an animal, the
## animals whose diet takes a plant; in the field guide's order.
func eaten_by(id: String) -> String:
	var eaters := {}
	var n := _note(id)
	if n.get("animal", false):
		for k in _guide:
			for p in _guide[k].get("prey", []):
				if p is Dictionary and p.get("name", "") == id:
					eaters[k] = true
	else:
		for k in _guide.get(id, {}).get("eaten_by", []):
			eaters[str(k)] = true
	var names := PackedStringArray()
	for m in notes + _extra:
		if eaters.has(m.get("id", "")):
			names.append(m["name"] + "s")
	return ", ".join(names)


# --- Focus --------------------------------------------------------------------------------

func _on_focus_changed(c: Control) -> void:
	if c == null or not visible or not _list.is_ancestor_of(c):
		return
	# Keep the focused row clear of the fades, its focus glow included.
	var margin := float(maxi(_fade.fade, _fade.fade_top))
	var top := c.get_global_rect().position.y - _list.get_global_rect().position.y
	var bottom := top + c.size.y
	var v := float(_scroll.scroll_vertical)
	var h := _scroll.size.y
	if top - margin < v:
		v = top - margin
	elif bottom + margin > v + h:
		v = bottom + margin - h
	_scroll.scroll_vertical = int(clampf(v, 0.0, maxf(_list.size.y - h, 0.0)))
