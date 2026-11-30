extends SceneTree
## MENU-TABS: the tabbed page's Populations and Colonists tabs over a fake shell and session
## (tests/menu_tabs_fixture.gd, round 5's sample in the real queries' shapes). Headless, no
## renderer:
##   LIBGL_ALWAYS_SOFTWARE=1 godot --headless --path game --script res://tests/menu_tabs_test.gd

const Fixture := preload("res://tests/menu_tabs_fixture.gd")
const PageScene := preload("res://ui/tabbed_page/tabbed_page.tscn")

var failures := 0


func _initialize() -> void:
	run()


func run() -> void:
	await test_strip()
	await test_colonists()
	await test_populations()
	if failures == 0:
		print("menu_tabs_test: all passed")
	else:
		print("menu_tabs_test: %d FAILED" % failures)
	quit(1 if failures > 0 else 0)


func check(ok: bool, what: String) -> void:
	if not ok:
		failures += 1
		print("  FAIL " + what)


func make_page(shell) -> Control:
	root.add_child(shell)
	var page: Control = PageScene.instantiate()
	page.shell = shell
	root.add_child(page)
	await process_frame
	return page


func free_all(page: Control, shell) -> void:
	page.queue_free()
	shell.queue_free()
	await process_frame


func test_strip() -> void:
	var shell = Fixture.shell()
	var page := await make_page(shell)
	var order := []
	for c in page.get_node("Center/Page/Top/Tabs/TabStrip").get_children():
		order.append(str(c.name))
	check(order == ["FieldguideTab", "PopulationsTab", "ColonistsTab", "SettingsTab"],
		"strip: Field guide, Populations, Colonists, Settings (%s)" % [order])
	page.open("populations", true)
	await process_frame
	check(page.tab == "populations" and page.populations.visible and not page.guide.visible,
		"strip: Populations opens with a world")
	check(page.enabled("colonists"), "strip: Colonists is on with a colony")
	page.step(1)
	await process_frame
	check(page.tab == "colonists" and page.colonists.visible and not page.populations.visible,
		"strip: RB from Populations reaches Colonists")
	page.step(1)
	await process_frame
	check(page.tab == "settings" and not page.colonists.visible, "strip: RB from Colonists reaches Settings")
	page.close()
	shell.colonists = false
	page.open("colonists", true)
	await process_frame
	check(not page.enabled("colonists") and page.tab == "settings",
		"strip: without a colony the Colonists tab is off and a request for it shows Settings")
	page.step(-1)
	await process_frame
	check(page.tab == "populations", "strip: LB skips the off Colonists tab")
	page.close()
	shell.world = false
	page.open("populations", false)
	await process_frame
	check(not page.enabled("populations") and not page.enabled("guide") and page.tab == "settings",
		"strip: with no world Populations and Field guide are off")
	await free_all(page, shell)


func test_colonists() -> void:
	var shell = Fixture.shell()
	var page := await make_page(shell)
	var col = page.colonists
	col.selected = 419
	page.open("colonists", true)
	await process_frame
	await process_frame
	var rows: Array = col.get_node("Columns/Table/Stack/BodyFade/BodyScroll/Pad/Rows").get_children()
	check(rows.size() == 18, "colonists: a row per colonist (%d)" % rows.size())
	check(col.get_node("Columns/Table/Stack/TitleMargin/Title/Count").text == "18 colonists", "colonists: the count")
	var r419 = col._rows.get(419)
	check(r419 != null and r419.button_pressed, "colonists: the picked colonist's row is selected")
	var content = r419.get_node("Content")
	check(content.get_node("Order").text == "Haul 61" and content.get_node("Carrying").text == "Wood 3"
		and content.get_node("Doing").text == "haul · deliver",
		"colonists: 419 reads haul · deliver, Haul 61, Wood 3 (%s, %s, %s)" % [content.get_node("Doing").text,
		content.get_node("Order").text, content.get_node("Carrying").text])
	var why: String = col._rows[421].get_node("Content/Status/Why").text
	check(why == "won't take hunt 54: it's too dangerous for them", "colonists: 421's status (%s)" % why)
	check(col._rows[423].get_node("Content/Status/Why").text == "stuck: it's under water", "colonists: 423 stuck")
	check(col._rows[418].get_node("Content/Status/Why").text == "", "colonists: no status without trouble")
	var detail: Control = col.get_node("Columns/Detail/Stack")
	check(detail.get_node("Name").title == "Colonist 419", "colonists: the panel names 419")
	check(detail.get_node("Facts/OrderCell/Value").text == "Haul order 61", "colonists: the panel's order")
	var went: String = detail.get_node("Facts/LastWentCell/Value").text
	check(went == "latrine · 05:51", "colonists: the last latrine visit's time of day (%s)" % went)
	var lines: Array = detail.get_node("LogLines").get_children()
	check(lines.size() == 2 and lines[1].get_node("Row/Text").text == "colonist 419 took the haul order."
		and lines[0].get_node("Row/Time").text == "05:51",
		"colonists: its two newest AI log lines, newest last")
	# A row clicked picks that colonist.
	col._rows[427].pressed.emit()
	await process_frame
	check(col.selected == 427 and detail.get_node("Name").title == "Colonist 427" and not col._rows[419].button_pressed,
		"colonists: a row click picks it")
	check(not detail.get_node("Facts/OrderCell").visible, "colonists: no order row for a colonist without one")
	# Follow asks for the picked colonist.
	var followed := []
	col.follow.connect(func(id): followed.append(id))
	detail.get_node("Actions/Follow").pressed.emit()
	check(followed == [427], "colonists: Follow asks to follow the picked colonist (%s)" % [followed])
	# The shortcut with none picked.
	page.close()
	col.selected = -1
	page.open("colonists", true)
	await process_frame
	check(col.selected == -1 and not detail.get_node("Name").visible and detail.get_node("Actions/Follow").disabled,
		"colonists: opened with -1, none is picked and Follow is off")
	followed.clear()
	col.press_follow()
	check(followed.is_empty(), "colonists: Follow with none picked does nothing")
	# A colonist gone from the colony is no longer picked.
	col.select(435)
	var reply: Dictionary = shell.session.replies["colony"]
	reply["colonists"] = reply["colonists"].filter(func(c): return int(c["id"]) != 435)
	col.apply(reply)
	check(col.selected == -1 and not col._rows.has(435), "colonists: a colonist gone drops its row and the pick")
	await free_all(page, shell)


func test_populations() -> void:
	var shell = Fixture.shell()
	var page := await make_page(shell)
	var pop = page.populations
	page.open("populations", true)
	# The history comes in a page (a game day) a frame.
	for k in 6:
		await process_frame
	var animals: Array = pop.get_node("Columns/List/Stack/ListFade/ListScroll/Rows/AnimalsMargin/AnimalRows").get_children()
	var plants: Array = pop.get_node("Columns/List/Stack/ListFade/ListScroll/Rows/PlantsMargin/PlantRows").get_children()
	var animal_names := animals.map(func(r): return r.species)
	check(animal_names.has("lanternjaw") and animal_names.has("chorister") and not animal_names.has("glowcap"),
		"populations: animals in their own group")
	check(plants.map(func(r): return r.species).has("latticevine"), "populations: plants (and the vine) in theirs")
	check(animals.size() + plants.size() == pop.notes.size(), "populations: a row per field-guide species")
	check(pop.selected == pop.notes[0]["id"], "populations: opens on the first species")
	pop.select("lanternjaw")
	var row = pop.row("lanternjaw")
	check(row.count == "7", "populations: the count now (%s)" % row.count)
	# The change over a day: the count now less the count a day ago (the oldest the span holds).
	var c: Dictionary = shell.session.replies["counts"]
	var i: int = c["species"].find("lanternjaw")
	var day_ago: int = -1
	for s in c["samples"]:
		if Fixture.NOW_S - float(s["sim_s"]) <= Fixture.DAY_S:
			day_ago = int(s["counts"][i])
			break
	check(row.change == 7 - day_ago, "populations: the change over 1 day (%d, want %d)" % [row.change, 7 - day_ago])
	# Its own scale: two species' small charts never share one.
	var a = pop.row("lanternjaw").get_node("Content/Spark")
	var b = pop.row("springturf").get_node("Content/Spark")
	check(not is_equal_approx(a.px_per_unit, b.px_per_unit), "populations: each small chart on its own scale")
	check(a.values.size() == 30, "populations: 30 bars in a row's chart")
	# The span changes every chart and the change.
	pop.set_span(0)
	check(pop.get_node("Columns/List/Stack/HeadMargin/Head/Chart").text == "Last 6 h", "populations: the span's head")
	check(pop.get_node("Columns/Detail/Stack/ChartBox/Margin/Stack/Axis/Start").text == "-6 h", "populations: the axis")
	var six_ago: int = -1
	for s in c["samples"]:
		if Fixture.NOW_S - float(s["sim_s"]) <= Fixture.DAY_S / 4.0:
			six_ago = int(s["counts"][i])
			break
	check(row.change == 7 - six_ago, "populations: the change over 6 h (%d, want %d)" % [row.change, 7 - six_ago])
	# Ten days on a world under three days old: the older bars stay empty.
	pop.set_span(2)
	var tall: PackedFloat32Array = pop.get_node("Columns/Detail/Stack/ChartBox/Margin/Stack/Bars").values
	check(tall.size() == 72 and tall[0] < 0.0 and tall[71] == 7.0, "populations: 72 tall bars, empty before the world, now last")
	pop.set_span(1)
	# The detail.
	var facts: Control = pop.get_node("Columns/Detail/Stack/Facts")
	check(pop.get_node("Columns/Detail/Stack/Head/Live/Stages").text == "5 adults · 2 juveniles", "populations: adults and juveniles")
	check(facts.get_node("BornCell/Value").text == "3", "populations: born today")
	var died: String = facts.get_node("DiedCell/Value").text
	check(died == "2 · 1 old age, 1 starved", "populations: died today with causes (%s)" % died)
	check(facts.get_node("EatsCell/Value").text == "Littershredders", "populations: eats most is the prey it killed most")
	check(facts.get_node("EatenCell/Value").text == "Veilhounds", "populations: eaten by its hunters")
	pop.select("littershredder")
	check(facts.get_node("DiedCell/Value").text == "4 · 4 killed by lanternjaws", "populations: a killing names the killers")
	pop.select("frondgrazer")
	check(facts.get_node("EatsCell/Value").text == "Foliage", "populations: without kills, the food it ate most")
	check(facts.get_node("DiedCell/Value").text == "0", "populations: none died today")
	pop.select("springturf")
	check(not facts.get_node("BornCell").visible and not facts.get_node("DiedCell").visible
		and not facts.get_node("EatsCell").visible, "populations: a plant has no births, deaths or diet rows")
	check(facts.get_node("EatenCell/Value").text == "Frondgrazers", "populations: a plant's eaters")
	# A new world (another generation) starts the series again.
	var before: int = pop._samples.size()
	shell.session.generation = 2
	pop._refresh()
	check(pop._samples.size() < before, "populations: a new generation drops the old world's series (%d)" % pop._samples.size())
	for k in 6:
		await process_frame
	check(pop._samples.size() == before, "populations: a new generation reads the whole series again (%d)" % pop._samples.size())
	await free_all(page, shell)
