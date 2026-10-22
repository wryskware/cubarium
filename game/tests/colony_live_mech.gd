extends SceneTree
## ORDERS-UI-LIVE mechanics probe (no picture): load a save, spawn colonists at a point, send
## paint edits straight to the session, and print the colony reply's orders every few seconds.
##   godot --headless --path game --script res://tests/colony_live_mech.gd -- --load DIR \
##       --at X,Y,Z [--run S] [--speed X] [--plan JSON]
## `--plan` is a list of {"t": wall s, "edit": {...}} or {"t": s, "pick": {x_m,y_m,z_m,radius_m}}.

var session
var load_dir := ""
var run_s := 60.0
var speed := 3.0
var at := [22.0, 4.0, 9.0]
var plan := []


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--load": load_dir = args[i + 1]
			"--run": run_s = float(args[i + 1])
			"--speed": speed = float(args[i + 1])
			"--at": at = Array(args[i + 1].split(",")).map(func(s): return float(s))
			"--plan": plan = JSON.parse_string(args[i + 1])
	go.call_deferred()


func until(cond: Callable, timeout_s: float) -> bool:
	var end := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while not cond.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
	return true


func wait_s(s: float) -> void:
	var end := Time.get_ticks_msec() + int(s * 1000.0)
	while Time.get_ticks_msec() < end:
		await process_frame


func line(d: Dictionary) -> String:
	var nd = d.get("not_delivered")
	var s := "#%d %s %s by=%s n=%s pr=%s" % [d["id"], d["kind"], d["status"], d.get("by"), d.get("cells"), d.get("priority")]
	if nd is Dictionary:
		s += " ND=%s" % nd.get("reason")
	if d.get("blocked") != null:
		s += " blocked=%s" % d["blocked"]
	if d.get("interrupted") is Dictionary:
		s += " INT=%s(%s)@%s" % [d["interrupted"]["cause"], d["interrupted"]["by"], d["interrupted"]["since"]]
	for r in d.get("refused", []):
		s += " REF=%s(%s)@%s" % [r["why"], r["by"], r["since"]]
	return s


## JSON numbers come back as floats; edits want whole numbers as ints.
func _ints(v):
	if v is Array:
		return v.map(func(x): return _ints(x))
	if v is float and v == floor(v):
		return int(v)
	return v


func report() -> void:
	var st: Dictionary = session.status()
	var r = session.query("colony", null)
	var clock = session.query("clock", null)
	print("T tick=%d %s" % [st["tick"], clock.get("time_of_day", "?") if clock is Dictionary else "?"])
	if not (r is Dictionary):
		print("  colony ", r)
		return
	for d in r.get("designations", []):
		print("  ", line(d))
	for c in r.get("colonists", []):
		print("  colonist %d job=%s/%s hunger=%.2f rest=%.2f fear=%.2f at=%s int=%s" % [c["id"], c.get("job"), c.get("phase"), c.get("hunger", 0), c.get("rest", 0), c.get("fear", 0), c.get("at"), c.get("interrupted")])
	print("  stores ", r.get("stores"))


func go() -> void:
	session = CubariumSession.new()
	session.load(load_dir)
	await until(func(): return int(session.status()["generation"]) > 0, 120.0)
	session.set_speed(speed)
	session.resume()
	await wait_s(2.0)
	print("SPAWN ", session.edit({"colony": {"op": "spawn", "at": at, "n": 4}}))
	var t0 := Time.get_ticks_msec()
	var steps := plan.duplicate()
	var next_report := 0.0
	while (Time.get_ticks_msec() - t0) / 1000.0 < run_s:
		var t := (Time.get_ticks_msec() - t0) / 1000.0
		while not steps.is_empty() and float(steps[0]["t"]) <= t:
			var s: Dictionary = steps.pop_front()
			if s.has("edit"):
				var e: Dictionary = s["edit"]
				var c: Dictionary = e["colony"]
				for k in ["at", "animals", "id", "dots", "n"]:
					if c.has(k):
						c[k] = _ints(c[k])
				print("EDIT ", JSON.stringify(e), " -> ", session.edit(e))
			if s.has("pick"):
				print("PICK ", JSON.stringify(s["pick"]), " -> ", JSON.stringify(session.query("pick", s["pick"])))
			if s.has("jobs_at"):
				print("JOBS_AT ", s["jobs_at"], " -> ", session.query("jobs_at", {"cell": _ints(s["jobs_at"]), "animal": int(s.get("animal", -1))}))
		if t >= next_report:
			next_report += 10.0
			report()
		await process_frame
	report()
	quit(0)
