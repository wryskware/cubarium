extends SceneTree
## REV-TABS 11: the Populations tab reads the count history in pages, keeps it across opens of
## the same world and draws a chart again only when its span or the series changed. Over the
## fake session (tests/menu_tabs_fixture.gd, which answers `counts` reads as the session does:
## `after_s`, `limit`, `more`, `newest_s`). Headless, no renderer:
##   LIBGL_ALWAYS_SOFTWARE=1 godot --headless --path game --script res://tests/populations_history_test.gd

const Fixture := preload("res://tests/menu_tabs_fixture.gd")
const PageScene := preload("res://ui/tabbed_page/tabbed_page.tscn")
## The ten days' samples, and a page of them: a game day's (the page reads no more at once).
const FULL := 2880
const PAGE_MAX := 288

var failures := 0


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var shell = Fixture.shell()
	var session = shell.session
	var held: int = session.replies["counts"]["samples"].size()
	root.add_child(shell)
	var page: Control = PageScene.instantiate()
	page.shell = shell
	root.add_child(page)
	await process_frame
	var pop = page.populations
	var tall: NeonBarChart = pop.get_node("Columns/Detail/Stack/ChartBox/Margin/Stack/Bars")

	# The first open: every read asks for a page, none carries more, and in a few frames the
	# charts show the whole history.
	page.open("populations", true)
	pop.select("lanternjaw")
	await frames(12)
	var reads: Array = session.counts_reads
	check(not reads.is_empty() and reads.all(func(r): return r["args"].has("limit") and int(r["args"]["limit"]) <= PAGE_MAX),
		"every counts read asks for a page of at most %d (%s)" % [PAGE_MAX, reads.map(func(r): return r["args"])])
	check(reads.all(func(r): return int(r["samples"]) <= PAGE_MAX), "no reply carries more than a page")
	var read_total := 0
	for r in reads:
		read_total += int(r["samples"])
	check(read_total == held, "the pages bring each of the %d samples once (%d)" % [held, read_total])
	check(tall.values == reference("lanternjaw", 72, 1.0, session), "the tall chart is the whole day's history once in")
	check(pop.row("lanternjaw").change == 7 - oldest_in_span("lanternjaw", 1.0, session),
		"the change over a day, from the whole history (%d)" % pop.row("lanternjaw").change)

	# Closed and opened again on the same world: only what is new is read.
	page.close()
	await process_frame
	session.counts_reads.clear()
	page.open("populations", true)
	await frames(2)
	reads = session.counts_reads
	var newest := float(session.replies["counts"]["samples"][-1]["sim_s"])
	check(not reads.is_empty() and reads.all(func(r): return r["args"].has("after_s") and is_equal_approx(float(r["args"]["after_s"]), newest)),
		"reopened on the same world, it reads after the newest sample it holds (%s)" % [reads.map(func(r): return r["args"])])
	check(reads.all(func(r): return int(r["samples"]) == 0), "and nothing old again")
	check(tall.values == reference("lanternjaw", 72, 1.0, session), "the history held is still shown")

	# Nothing new (paused): a refresh draws no chart again.
	var drawn := []
	var on_drawn := func(id: String, bars: int): drawn.append([id, bars])
	pop.chart_drawn.connect(on_drawn)
	pop._refresh()
	pop._refresh()
	check(drawn.is_empty(), "a refresh with nothing new draws no chart (%s)" % [drawn])

	# The span or a new sample draws the charts again.
	pop.set_span(0)
	check(tall.values == reference("lanternjaw", 72, 0.25, session), "the 6 h span draws the 6 h chart")
	check(drawn.any(func(d): return d[0] == "lanternjaw"), "a new span draws the chart afresh (%s)" % [drawn])
	pop.chart_drawn.disconnect(on_drawn)
	pop.set_span(1)
	var c: Dictionary = session.replies["counts"]
	var counts: Array = c["samples"][-1]["counts"].duplicate()
	counts[c["species"].find("lanternjaw")] = 40
	c["samples"].append({"tick": int(c["samples"][-1]["tick"]) + 6000, "sim_s": newest + 300.0, "counts": counts})
	pop._refresh()
	check(tall.values == reference("lanternjaw", 72, 1.0, session) and tall.values[71] == 40.0,
		"a new sample joins the chart (last bar %s)" % tall.values[71])

	# A full ten days: the first open still reads it in pages, the frames each a page.
	var ten := Fixture.shell()
	var cs: Dictionary = ten.session.replies["counts"]
	var samples := []
	for k in FULL:
		var row := []
		for j in cs["species"].size():
			row.append(100 + (k * 7 + j * 13) % 50)
		samples.append({"tick": k * 6000, "sim_s": k * 300.0, "counts": row})
	cs["samples"] = samples
	root.add_child(ten)
	var page2: Control = PageScene.instantiate()
	page2.shell = ten
	root.add_child(page2)
	await process_frame
	page2.open("populations", true)
	page2.populations.select("springturf")
	var first: Array = ten.session.counts_reads.duplicate()
	check(first.size() == 1 and int(first[0]["samples"]) <= PAGE_MAX,
		"opening on ten days reads one page in the opening frame (%s)" % [first])
	await frames(FULL / PAGE_MAX + 3)
	page2.populations.set_span(2)
	var tall2: NeonBarChart = page2.populations.get_node("Columns/Detail/Stack/ChartBox/Margin/Stack/Bars")
	check(tall2.values == reference("springturf", 72, 10.0, ten.session), "the ten days' chart once they are in")

	page.queue_free()
	page2.queue_free()
	shell.queue_free()
	ten.queue_free()
	await process_frame
	print("populations_history_test: %s" % ("all passed" if failures == 0 else "%d FAILED" % failures))
	quit(1 if failures > 0 else 0)


func frames(n: int) -> void:
	for i in n:
		await process_frame


func check(ok: bool, what: String) -> void:
	if not ok:
		failures += 1
		print("  FAIL " + what)
	else:
		print("  ok   " + what)


## The chart the requirement gives: the span (days) in `n` slices ending at the newest sample,
## each bar the count of the newest sample in its slice, a slice without one carrying the bar
## before, -1 before the first.
func reference(id: String, n: int, days: float, session) -> PackedFloat32Array:
	var c: Dictionary = session.replies["counts"]
	var i: int = c["species"].find(id)
	var samples: Array = c["samples"]
	var window := float(c["day_length_s"]) * days
	var now := float(samples[-1]["sim_s"])
	var step := window / n
	var out := PackedFloat32Array()
	out.resize(n)
	out.fill(-1.0)
	var best := []
	best.resize(n)
	best.fill(-INF)
	for s in samples:
		var age := now - float(s["sim_s"])
		if age < 0.0 or age >= window:
			continue
		var b := n - 1 - int(floorf(age / step))
		if float(s["sim_s"]) > best[b]:
			best[b] = float(s["sim_s"])
			out[b] = float(s["counts"][i])
	for b in range(1, n):
		if out[b] < 0.0 and out[b - 1] >= 0.0:
			out[b] = out[b - 1]
	return out


func oldest_in_span(id: String, days: float, session) -> int:
	var c: Dictionary = session.replies["counts"]
	var i: int = c["species"].find(id)
	var now := float(c["samples"][-1]["sim_s"])
	for s in c["samples"]:
		if now - float(s["sim_s"]) <= float(c["day_length_s"]) * days:
			return int(s["counts"][i])
	return -1
