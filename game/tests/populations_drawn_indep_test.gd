extends SceneTree
## REV-LEFTOVERS-TESTS (independent pass on the Populations page's fresh-chart report,
## rev-leftovers d02a9fa22): a refresh with nothing new draws no chart afresh; a new sample
## draws the shown species' chart afresh once, and the refresh after it draws none again; a new
## span draws it afresh. Observed through the page's `chart_drawn` signal and what the tall
## chart shows, over the fake session (tests/menu_tabs_fixture.gd). Headless:
##   LIBGL_ALWAYS_SOFTWARE=1 timeout 270 godot --headless --path game --script res://tests/populations_drawn_indep_test.gd

const Fixture := preload("res://tests/menu_tabs_fixture.gd")
const PageScene := preload("res://ui/tabbed_page/tabbed_page.tscn")

var failures := 0


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var shell = Fixture.shell()
	var session = shell.session
	root.add_child(shell)
	var page: Control = PageScene.instantiate()
	page.shell = shell
	root.add_child(page)
	await process_frame
	var pop = page.populations
	var tall: NeonBarChart = pop.get_node("Columns/Detail/Stack/ChartBox/Margin/Stack/Bars")
	page.open("populations", true)
	pop.select("lanternjaw")
	for i in 12:
		await process_frame
	check(not ("charts_drawn" in pop), "the page has no public draw counter")

	var drawn := []
	pop.chart_drawn.connect(func(id: String, bars: int): drawn.append([id, bars]))
	pop._refresh()
	pop._refresh()
	check(drawn.is_empty(), "refreshes with nothing new draw nothing afresh (%s)" % [drawn])

	# A new sample: the shown species' chart is drawn afresh, with the new count in it.
	var c: Dictionary = session.replies["counts"]
	var counts: Array = c["samples"][-1]["counts"].duplicate()
	var i: int = c["species"].find("lanternjaw")
	counts[i] = int(counts[i]) + 11
	c["samples"].append({"tick": int(c["samples"][-1]["tick"]) + 6000, "sim_s": float(c["samples"][-1]["sim_s"]) + 300.0, "counts": counts})
	pop._refresh()
	var bars := tall.values.size()
	check(bars > 0 and tall.values[bars - 1] == float(counts[i]), "fixture: the new sample is on the chart (%s)" % [tall.values[bars - 1] if bars > 0 else "none"])
	check(drawn.any(func(d): return d[0] == "lanternjaw"), "a new sample draws the shown chart afresh (%s)" % [drawn])
	var keys := {}
	for d in drawn:
		keys[str(d)] = int(keys.get(str(d), 0)) + 1
	check(keys.values().all(func(n): return n == 1), "each chart is drawn afresh once for the sample (%s)" % [drawn])

	# Nothing new after it: nothing afresh again.
	drawn.clear()
	pop._refresh()
	check(drawn.is_empty(), "the refresh after the sample draws nothing afresh (%s)" % [drawn])

	# Another span: the shown chart afresh.
	pop.set_span(0)
	check(drawn.any(func(d): return d[0] == "lanternjaw"), "a new span draws the shown chart afresh (%s)" % [drawn])

	page.queue_free()
	shell.queue_free()
	await process_frame
	print("populations_drawn_indep_test: %s" % ("all passed" if failures == 0 else "%d FAILED" % failures))
	quit(1 if failures > 0 else 0)


func check(ok: bool, what: String) -> void:
	if not ok:
		failures += 1
		print("  FAIL " + what)
	else:
		print("  ok   " + what)
