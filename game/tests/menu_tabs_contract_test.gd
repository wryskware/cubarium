extends SceneTree
## Independent checks of the tabbed pages with deliberately small query replies.

const Fixture := preload("res://tests/menu_tabs_fixture.gd")
const Page := preload("res://ui/tabbed_page/tabbed_page.tscn")
const DAY_S := 1440.0
const SMALL := "bellwing"
const LARGE := "springturf"

var failures := 0
var passed := 0
var failed := 0


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var shell := Fixture.FakeShell.new()
	shell.session = Fixture.FakeSession.new()
	shell.session.replies = {
		"populations": {
			"animals": [
				{"species": SMALL, "adults": 13, "juveniles": 4},
				{"species": "colonist", "adults": 3},
			],
			"plants": [{"species": LARGE, "stands": 720}],
		},
		"counts": {
			"day_length_s": DAY_S, "species": [SMALL, LARGE],
			"samples": [
				{"tick": 1, "sim_s": 0.0, "counts": [2, 900]},
				{"tick": 2, "sim_s": DAY_S * 0.5, "counts": [5, 800]},
				{"tick": 3, "sim_s": DAY_S * 1.25, "counts": [8, 650]},
				{"tick": 4, "sim_s": DAY_S * 1.5, "counts": [11, 500]},
			],
			"today": {
				"born": {SMALL: 3}, "died": {SMALL: {"drowned": 2}},
				"meals": {SMALL: {"nectar": 2.0}},
			},
		},
	}
	var page = Page.instantiate()
	page.shell = shell
	root.add_child(shell)
	root.add_child(page)
	page.open("populations", shell.has_world())
	await process_frame
	if OS.get_cmdline_user_args().has("--scale"):
		test_species_chart_scales(page.populations)
	else:
		test_span_updates_rows_and_detail(page.populations)
		test_species_chart_scales(page.populations)
		test_population_groups_and_plant_detail(page.populations)
		test_colonist_rows_and_detail(page, shell)
		test_tab_availability(page, shell)
	page.queue_free()
	shell.queue_free()
	await process_frame
	print("MENU TAB CONTRACTS %d passed, %d failed" % [passed, failed])
	quit(int(failures != 0))


func check(ok: bool, detail: String) -> void:
	if not ok:
		failures += 1
		print("  FAIL " + detail)


func verdict(before: int, test_name: String) -> void:
	var ok := before == failures
	passed += int(ok)
	failed += int(not ok)
	print(("%s " % ("PASS" if ok else "FAIL")) + test_name)


func bar_height(chart: NeonBarChart, value: float) -> float:
	return maxf(0.0, (value - chart.baseline) * chart.px_per_unit)


func test_span_updates_rows_and_detail(pop) -> void:
	var before := failures
	var small = pop.row(SMALL)
	var large = pop.row(LARGE)
	small.pressed.emit()
	var small_chart: NeonBarChart = small.get_node("Content/Spark")
	var large_chart: NeonBarChart = large.get_node("Content/Spark")
	var detail: NeonBarChart = pop._bars
	var charts: Array[NeonBarChart] = [small_chart, large_chart, detail]
	var previous := charts.map(func(chart): return chart.values.duplicate())
	# Each pair is the live count minus the fixture count at the start of the span.
	var cases := [
		[0, 17 - 8, 720 - 650],
		[2, 17 - 2, 720 - 900],
		[1, 17 - 5, 720 - 800],
	]
	for case in cases:
		pop._span_buttons[case[0]].pressed.emit()
		check(int(small.get_node("Content/Change").text) == case[1], "Bellwing change for span %d" % case[0])
		check(int(large.get_node("Content/Change").text) == case[2], "Springturf change for span %d" % case[0])
		for i in charts.size():
			var chart: NeonBarChart = charts[i]
			check(chart.values != previous[i], "chart %d refreshed with span %d" % [i, case[0]])
			previous[i] = chart.values.duplicate()
			if case[0] == 2:
				check(bar_height(chart, chart.values[0]) < 0.001
					and bar_height(chart, chart.values[-1]) > 0.0,
					"chart %d leaves the earlier part of a young world empty" % i)
	verdict(before, "a single span control updates all changes and charts, leaving pre-world time blank")


func test_species_chart_scales(pop) -> void:
	var before := failures
	pop._span_buttons[1].pressed.emit()
	pop.row(SMALL).pressed.emit()
	for species in [SMALL, LARGE]:
		var spark: NeonBarChart = pop.row(species).get_node("Content/Spark")
		var heights := Array(spark.values).map(func(value): return bar_height(spark, value))
		check(heights.max() >= spark.size.y * 0.5 and heights.max() > heights.min(),
			"%s uses its own chart height (peak %s, chart %s)" % [species, heights.max(), spark.size.y])
	check(is_zero_approx(pop._bars.baseline), "the selected species detail starts at zero")
	verdict(before, "a small-count species and a large-count species each use their chart height")


func field_guide_by_group() -> Dictionary:
	var groups := {"Animals": {}, "Plants": {}}
	var entry := {}
	for line in FileAccess.get_file_as_string("res://data/field_guide.md").split("\n"):
		if line.begins_with("## "):
			entry = {"name": line.trim_prefix("## ")}
		elif line.begins_with("id: "):
			entry["id"] = line.trim_prefix("id: ")
		elif line.begins_with("swatch: "):
			entry["colour"] = Color(line.trim_prefix("swatch: "))
		elif line.begins_with("kind: "):
			var group := "Animals" if line == "kind: Animal" else "Plants"
			groups[group][entry["id"]] = entry
	return groups


func test_population_groups_and_plant_detail(pop) -> void:
	var before := failures
	var groups := field_guide_by_group()
	var last_index := -1
	for heading in ["Animals", "Plants"]:
		var header: Control = pop._list.get_node(heading + "Header")
		var rows: Array = (pop._animal_rows if heading == "Animals" else pop._plant_rows).get_children()
		var expected: Dictionary = groups[heading]
		check(not expected.is_empty() and header.get_node("Row/Label").text.to_lower() == heading.to_lower()
			and int(header.get_node("Row/Count").text) == expected.size()
			and rows.size() == expected.size(), "%s heading and species total" % heading)
		check(header.get_index() > last_index, "animals are above plants")
		last_index = header.get_index()
		var seen := {}
		for row in rows:
			check(expected.has(row.species) and not seen.has(row.species), "%s belongs once in %s" % [row.species, heading])
			if expected.has(row.species):
				check(row.get_node("Content/Swatch").color.is_equal_approx(expected[row.species]["colour"]),
					"%s has its field-guide colour" % row.species)
			seen[row.species] = true
	check(pop.row("colonist") == null, "colonists appear only in their own tab")
	pop.row(SMALL).pressed.emit()
	for fact in ["Born", "Died", "Eats"]:
		check(pop._facts.get_node(fact + "Cell").is_visible_in_tree(), "animal detail has %s" % fact)
	pop.row(LARGE).pressed.emit()
	check(pop._detail.get_node("Head/Who/Name").title == groups["Plants"][LARGE]["name"],
		"selecting springturf updates the detail name")
	for fact in ["Born", "Died", "Eats"]:
		check(not pop._facts.get_node(fact + "Cell").is_visible_in_tree()
			and not pop._facts.get_node(fact + "LabelCell").is_visible_in_tree(), "plant detail omits %s" % fact)
	verdict(before, "species are grouped, counted, and coloured from the field guide with plant-specific detail")


func test_colonist_rows_and_detail(page, shell: Fixture.FakeShell) -> void:
	var before := failures
	var workers := [
		{"id": 31, "job": "hauling", "phase": "returning", "carry": {"item": "wood", "items": 4},
			"hunger": 0.19, "rest": 0.64, "fear": 0.38, "refused": [{"designation": 309, "why": "hunger"}]},
		{"id": 56, "job": "building", "phase": "working", "blocked": "no_path"},
		{"id": 72, "job": "resting", "phase": "walking", "interrupted": {"designation": 309, "cause": "fled"}},
	]
	shell.session.replies["colony"] = {
		"colonists": workers,
		"designations": [{"id": 309, "by": 31, "kind": "gather", "status": "claimed"}],
	}
	page.open("colonists", shell.has_world())
	var col = page.colonists
	var rows: Array = col._list.get_children()
	var by_id := {}
	for row in rows:
		by_id[int(row.get_node("Content/Id").text)] = row
	check(rows.size() == workers.size() and by_id.has_all([31, 56, 72]), "one row per colonist")
	if by_id.has_all([31, 56, 72]):
		var contents = by_id[31].get_node("Content")
		check("hauling" in contents.get_node("Doing").text and "returning" in contents.get_node("Doing").text,
			"roster shows job and phase")
		check("Gather" in contents.get_node("Order").text and "309" in contents.get_node("Order").text,
			"roster shows the held order")
		check("Wood" in contents.get_node("Carrying").text and "4" in contents.get_node("Carrying").text,
			"roster shows carried item and quantity")
		for need in ["hunger", "rest", "fear"]:
			check(is_equal_approx(contents.get_node(need.capitalize()).value, workers[0][need]), "roster %s" % need)
		var refused: NeonMark = contents.get_node("Status/Mark")
		var red := refused.colour()
		check(refused.kind == NeonMark.Kind.REFUSED and red.r > maxf(red.g, red.b)
			and "hungry" in contents.get_node("Status/Why").text, "refusal has a red X and the reason")
		check(by_id[56].get_node("Content/Status/Mark").kind == NeonMark.Kind.STUCK, "stuck shows !")
		check(by_id[72].get_node("Content/Status/Mark").kind == NeonMark.Kind.INTERRUPTED, "interrupted shows ||")
		by_id[56].pressed.emit()
		check("56" in col._name.title and "building" in col._doing.text and not col._follow.disabled,
			"picking a different row fills its detail and enables Follow")
	col.open_on(-1)
	check("no colonist picked" in col._doing.text.to_lower() and col._follow.disabled, "no pick is explained and Follow is off")
	verdict(before, "the roster shows work, order, carrying, needs, status, and selection")


func test_tab_availability(page, shell: Fixture.FakeShell) -> void:
	var before := failures
	shell.world = false
	page.open("populations", shell.has_world())
	check(not page.enabled("populations") and not page.enabled("colonists"), "neither tab is enabled without a world")
	check(page.tab != "populations" and page.enabled(page.tab)
		and page.contents[page.tab].is_visible_in_tree(), "an unavailable tab opens a visible fallback")
	shell.world = true
	shell.colonists = false
	page.open("colonists", shell.has_world())
	check(page.enabled("populations") and not page.enabled("colonists"), "no colony gates only the Colonists tab")
	check(page.tab != "colonists" and page.enabled(page.tab)
		and page.contents[page.tab].is_visible_in_tree(), "an unavailable Colonists tab also has a visible fallback")
	shell.colonists = true
	page._process(INF)
	check(page.visible and page.enabled("colonists"), "founding a colony enables its tab while the page is open")
	shell.colonists = false
	page._process(INF)
	check(page.visible and not page.enabled("colonists") and page.enabled("populations"),
		"leaving colony mode disables only its own tab without closing the page")
	verdict(before, "availability follows world and colony state and disabled requests land on visible content")
