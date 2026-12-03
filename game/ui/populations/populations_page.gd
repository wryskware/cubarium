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
## sim. The count series is read in pages of a game day (the ten days are 2880 samples), one a
## frame until it has caught up, and kept while the page is closed: reopening the page on the
## same world reads only what is new. Each chart is drawn again only when its span or the series
## has changed.

## Species `id`'s chart in `bars` bars was drawn afresh (not from its cache): a refresh with
## nothing new draws none.
signal chart_drawn(id: String, bars: int)

const FieldGuide := preload("res://ui/field_guide/field_guide.gd")
const ROW := preload("res://ui/populations/population_row.tscn")
const NOTES := "res://data/field_guide.md"
const REFRESH_S := 1.0
## Samples asked for in one read of the count series: a game day's (REV-TABS 11).
const COUNTS_PAGE := 288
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
var _samples: Array = []  # the series shown, oldest first
## Reading the whole series again (a new world, a kind joined it, or it started again), in
## pages into _incoming; the charts show _samples until it is in.
var _loading := false
var _incoming: Array = []
var _incoming_species: Array = []
## Each chart and change start drawn, by species and bars: {key, bars, start}.
var _charts := {}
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
		_species = []
		_index.clear()
		_charts.clear()
		_guide.clear()
		_read_again()
	if _guide.is_empty():
		_load_guide(s)
	var pops = s.query("populations", null)
	_populations = pops if pops is Dictionary else {}
	_add_census_rows()
	var into: Array = _incoming if _loading else _samples
	var args := {"limit": COUNTS_PAGE}
	if not into.is_empty():
		args["after_s"] = float(into[-1].get("sim_s", 0.0))
	take_counts(s.query("counts", args), args.get("after_s"))
	_show_rows()
	_show_detail()


## Read the whole series again, in pages, from the next read.
func _read_again() -> void:
	_loading = true
	_incoming = []
	_incoming_species = []
	_refresh_left = 0.0


func _load_guide(s) -> void:
	var g = s.query("guide", null)
	if g is Dictionary:
		for e in g.get("animals", []) + g.get("plants", []):
			_guide[e["name"]] = e


## A `counts` reply to a read after simulated second `after` (null: from the start): its new
## samples join the series (ten game days of them kept), and its today replaces the last. A
## reply with `more` asks for the next page on the next frame; a series that started again
## (its newest before `after`), or one a kind joined (in a new order), is read again.
func take_counts(c, after = null) -> void:
	if not (c is Dictionary):
		return
	_day_length = float(c.get("day_length_s", 86400.0))
	var t = c.get("today")
	_today = t if t is Dictionary else {}
	var species: Array = c.get("species", [])
	var fresh: Array = c.get("samples", [])
	var newest = c.get("newest_s")
	if after != null and (newest == null or float(newest) < float(after)):
		# Started again (time went back): what is held is no longer this world's.
		_samples = []
		_read_again()
		return
	var into: Array = _incoming if _loading else _samples
	if not into.is_empty() and species != (_incoming_species if _loading else _species):
		# A kind joined the series: the samples held are in the old order, so read them again.
		_read_again()
		return
	if _loading:
		_incoming_species = species
		_incoming.append_array(fresh)
		if not c.get("more", false):
			_loading = false
			_samples = _incoming
			_incoming = []
			_set_species(species)
	else:
		_set_species(species)
		_samples.append_array(fresh)
	if c.get("more", false):
		_refresh_left = 0.0
	var keep := _day_length * float(SPANS[-1]) + 600.0
	if not _samples.is_empty():
		var now := float(_samples[-1].get("sim_s", 0.0))
		while not _samples.is_empty() and float(_samples[0].get("sim_s", 0.0)) < now - keep:
			_samples.pop_front()


func _set_species(species: Array) -> void:
	if species == _species and not _index.is_empty():
		return
	_species = species
	_index.clear()
	for i in species.size():
		_index[str(species[i])] = i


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
			if p.has("cover_faces"):
				var cover := float(p["cover_faces"])
				var sub := "%s face-equivalents" % FieldGuide.format_count(cover)
				if n > 0:
					sub = "%s · %s" % [_plural(n, "stand"), sub]
				return {"count": n + cover, "sub": sub}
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
## the series doesn't reach (before the world was opened, or a species it doesn't count). Reads
## the newest sample of each slice (found by halving), not every sample.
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
	var j := _samples.size() - 1
	while j >= 0:
		var smp: Dictionary = _samples[j]
		var age := now - float(smp.get("sim_s", 0.0))
		if age >= window:
			break
		var slot := n - 1 - int(floorf(age / step))
		if age >= 0.0 and out[slot] < 0.0:
			# newest first: the newest counted sample in a slice wins
			var v = _count_in(smp, i)
			if v != null:
				out[slot] = float(v)
		if age >= 0.0 and out[slot] >= 0.0:
			# On to the newest sample of the slice before.
			j = mini(j - 1, _at_or_before(now - float(n - slot) * step + step * 1e-6))
		else:
			j -= 1
	var seen := false
	for b in n:
		if out[b] >= 0.0:
			seen = true
		elif seen:
			out[b] = out[b - 1]
	return out


## The index of the newest sample at or before simulated second `t`; -1 when none is.
func _at_or_before(t: float) -> int:
	var lo := 0
	var hi := _samples.size()
	while lo < hi:
		var mid := (lo + hi) >> 1
		if float(_samples[mid].get("sim_s", 0.0)) <= t:
			lo = mid + 1
		else:
			hi = mid
	return lo - 1


## The change over the span: the count now less the oldest count the span holds; null without
## a series.
func change(id: String):
	var start = _chart(id, ROW_BARS)["start"]
	return live(id)["count"] - start if start != null else null


## The oldest count of species `id` the span holds; null without one.
func _span_start(id: String):
	var i: int = _index.get(id, -1)
	if _samples.is_empty() or i < 0:
		return null
	var window := _day_length * float(SPANS[span])
	var now := float(_samples[-1].get("sim_s", 0.0))
	for j in range(maxi(_at_or_before(now - window) - 1, 0), _samples.size()):
		var smp: Dictionary = _samples[j]
		var v = _count_in(smp, i)
		if v != null and now - float(smp.get("sim_s", 0.0)) <= window:
			return v
	return null


## Species `id`'s chart in `n` bars and its span's oldest count, drawn again only when the span
## or the series (its newest and oldest sample, its order) has changed since last drawn.
func _chart(id: String, n: int) -> Dictionary:
	var key := [span, _samples.size(), _index.get(id, -1), _day_length,
		float(_samples[-1].get("sim_s", 0.0)) if not _samples.is_empty() else -1.0,
		float(_samples[0].get("sim_s", 0.0)) if not _samples.is_empty() else -1.0]
	var k := "%s/%d" % [id, n]
	var c: Dictionary = _charts.get(k, {})
	if c.get("key") != key:
		c = {"key": key, "bars": bar_values(id, n), "start": _span_start(id)}
		_charts[k] = c
		chart_drawn.emit(id, n)
	return c


## Sample `smp`'s count at index `i`; null where the census didn't report the kind then.
static func _count_in(smp: Dictionary, i: int):
	var counts: Array = smp.get("counts", [])
	return counts[i] if i < counts.size() else null


func _show_rows() -> void:
	for id in _rows:
		var r = _rows.get(id)
		if r == null:
			continue
		r.count = FieldGuide.format_count(live(id)["count"])
		var d = change(id)
		r.has_change = d != null
		r.change = float(d) if d != null else 0.0
		var bars: PackedFloat32Array = _chart(id, ROW_BARS)["bars"]
		if not r.has_meta(&"bars") or r.get_meta(&"bars") != bars:
			r.set_meta(&"bars", bars)
			r.set_series(bars)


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
	_detail.get_node("Head/Live/Count").text = FieldGuide.format_count(l["count"])
	_detail.get_node("Head/Live/Stages").text = l["sub"]
	var vals: PackedFloat32Array = _chart(selected, DETAIL_BARS)["bars"]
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
