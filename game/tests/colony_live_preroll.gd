extends SceneTree
## ORDERS-UI-LIVE pre-roll (no picture, no renderer): load the grown world and run it to its
## first dawn as the colony quicks do (`grown::first_dawn_min`: the first whole minute whose
## start has the sun up), then save it there for the drive to load.
##   godot --headless --path game --script res://tests/colony_live_preroll.gd -- --load DIR --out DIR

var session
var load_dir := ""
var out := ""


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--load": load_dir = args[i + 1]
			"--out": out = args[i + 1]
	go.call_deferred()


func until(cond: Callable, timeout_s: float) -> bool:
	var end := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while not cond.call():
		if Time.get_ticks_msec() >= end:
			return false
		await process_frame
	return true


func night() -> Variant:
	var c = session.query("clock", null)
	return bool(c["night"]) if c is Dictionary and c.has("night") else null


func go() -> void:
	session = CubariumSession.new()
	session.load(load_dir)
	if not await until(func(): return int(session.status()["generation"]) > 0, 300.0):
		print("PREROLL load failed ", session.status())
		quit(1)
		return
	session.set_speed(64.0)
	session.resume()
	var was_night = null
	var last_print := 0
	while true:
		await process_frame
		var n = night()
		if n == null:
			continue
		var tick: int = session.status()["tick"]
		if Time.get_ticks_msec() - last_print > 30000:
			last_print = Time.get_ticks_msec()
			print("PREROLL tick=%d clock=%s" % [tick, JSON.stringify(session.query("clock", null))])
		# A whole minute's start with the sun up after one with it down (ticks at 20 Hz).
		if was_night == true and n == false:
			break
		was_night = n
	session.pause()
	var st: Dictionary = session.status()
	print("PREROLL dawn tick=%d clock=%s" % [st["tick"], JSON.stringify(session.query("clock", null))])
	session.save(out)
	var saved := await until(func():
		for k in session.take_notices():
			print("NOTICE ", k)
			if k.get("kind", "") in ["saved", "save_failed"]:
				return true
		return false, 600.0)
	print("PREROLL saved=%s into %s" % [saved, out])
	quit(0 if saved else 1)
