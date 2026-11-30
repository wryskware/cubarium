extends SceneTree
## **ORDERS-UI-LIVE: the colony HUD on the real loop** — the app shell (main.tscn) with its
## real session, world view and colony HUD on a loaded world, played by a script: camera
## moves, brush strokes and clicks sent as mouse and key events (the HUD's own input path),
## hovers on the marks, the card's dots, log clicks. Everything the HUD shows comes from the
## session; nothing here edits a colonist's state. Never a window on the screen:
##
##   scripts/hidden.sh env CUBARIUM_GODOT_GPU=1 scripts/run-game.sh --resolution 1920x1080 \
##       --script res://tests/colony_live_drive.gd -- --load WORLD_DIR --plan PLAN.json --out DIR
##
## The plan (JSON): `site` (metres: the camera's focus and the dev spawn's point), `camera`
## (`yaw`, `pitch`, `zoom` applied once the free camera is on), `speed` (the session's),
## `video_s`, `rate` (sim seconds per video second), `fps`, `auto_stills`, and `steps`, each
## `{"t": sim seconds after the spawn, "do": ...}` (see `_step`). Times are sim time, so the
## video plays the same whatever pace the sim keeps on this machine.
##
## **The video** is keyed to sim ticks, not wall time: frame k shows the newest picture once
## the sim has reached the spawn tick + k × rate × 20 / fps (a frame is repeated when the sim
## jumps past several), piped raw into ffmpeg (x264, yuv444p, crf 12). Stills are the same
## frames saved as PNG at named moments, with each one's crop box in DIR/marks.json for
## `python3 game/tests/colony_hud_sheet.py DIR`. DIR/events.json lists every refusal,
## interruption and impossible order the session reported (tick, colonist, order, reason).

const MainScene := preload("res://main.tscn")
const Log := preload("res://ui/colony/colony_log.gd")
const Brush := preload("res://ui/colony/colony_brush.gd")
const Look := preload("res://ui/colony/colony_look.gd")
const Dev := preload("res://ui/colony/colony_dev.gd")
const TICK_HZ := 20.0
## Where the display's own cursor waits (`_park_os_mouse`): the picture's bottom-right corner.
const OS_MOUSE_PARK := Vector2(1916, 1076)
## Where a stroke's points are centred when the aim left some under a panel (`_aim_clear`),
## and how far round the panels counts as under them.
const OPEN_CENTRE := Vector2(800, 560)
const PANEL_PAD := 60.0

var load_dir := ""
var plan_path := ""
var out := ""
var plan := {}
var main
var session
var view
var hud
var cursor: Control

var spawn_tick := -1
var site: Array = []
var tick := 0
var voxel_m := 0.125
var pointer := Vector2(-1, -1)
var buttons := 0
var busy := false
var shot_states := {}
var boxes := {}
var marks := {}
var events: Array = []
var last_colony := {}
var _seen_events := {}
var _next_report := 0.0
var _target_meta: Array = []
## ORDERS-UI-LIVE-4: the first impossible order's event, shot at the next pause between steps.
var _impossible := {}
var _impossible_tries := 0
var _state_tries := {}

# The video.
var video_s := 180.0
var rate := 3.0
var fps := 30
var frames_written := 0
var _ff := {}
var _ff_format := ""
var _want_still := ""
var _still_box := []
var _done := false


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--load": load_dir = args[i + 1]
			"--plan": plan_path = args[i + 1]
			"--out": out = args[i + 1]
	plan = JSON.parse_string(FileAccess.get_file_as_string(plan_path)) if plan_path != "" else {}
	if not (plan is Dictionary):
		push_error("colony_live_drive: no plan")
		quit(2)
		return
	video_s = float(plan.get("video_s", 180.0))
	rate = float(plan.get("rate", 3.0))
	fps = int(plan.get("fps", 30))
	DirAccess.make_dir_recursive_absolute(out)
	run.call_deferred()


func say(text: String) -> void:
	print("DRIVE [tick %d, t %.1f] %s" % [tick, sim_t(), text])


func sim_t() -> float:
	return (tick - spawn_tick) / TICK_HZ if spawn_tick >= 0 else -1.0


func frame() -> void:
	await process_frame
	var st = session.status() if session != null else null
	if st is Dictionary:
		tick = int(st.get("tick", tick))
	_watch()


func frames(n: int) -> void:
	for i in n:
		await frame()


## Wait `s` sim seconds (frames go by meanwhile).
func wait_sim(s: float) -> void:
	var end := tick + int(s * TICK_HZ)
	while tick < end and not _done:
		await frame()


## The session's send-now, take-later calls (HUD-NONBLOCK): a read or an edit goes out with
## `query_send` / `edit_send` and its reply is taken on later frames, so the drive never
## blocks a frame either. The reply, or null when it was lost or did not come in `timeout_s`
## (wall seconds).
func ask(name: String, args) -> Variant:
	return await _take(session.query_send(name, args), "ask %s" % name)


func send_edit(payload: Dictionary) -> Variant:
	return await _take(session.edit_send(payload), "edit")


func _take(ticket: int, what: String, timeout_s := 10.0) -> Variant:
	var end := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while true:
		var r := Brush.take(session, ticket)
		match r["state"]:
			"ready":
				return r["reply"]
			"lost":
				say("%s: reply lost (%s)" % [what, r.get("why", "?")])
				return null
		if Time.get_ticks_msec() >= end:
			say("%s: no reply in %.0f s" % [what, timeout_s])
			return null
		await frame()
	return null


## The newest stroke's reply once the brush has taken it (bounded), for the drive's log line.
## ORDERS-UI-LIVE-5: capture 4's fell stroke logged a null reply although its orders were made:
## wait on that stroke's own ticket (the brush's `last_state`), and when no reply is there,
## log the ticket's state, the brush's state and what is still in flight.
func _brush_settled(timeout_s := 10.0) -> void:
	var settled := await until(func(): return hud.brush.state != Brush.State.ASKING and hud.brush.last_state != "pending", timeout_s)
	if hud.brush.last_reply == null and not hud.brush.last_payload.is_empty():
		say("NULL REPLY: ticket %d state %s (settled %s), brush state %d, %d in flight" % [hud.brush.last_ticket,
			hud.brush.last_state, str(settled), hud.brush.state, hud.brush.in_flight.size()])


func until(cond: Callable, timeout_s: float) -> bool:
	var end := Time.get_ticks_msec() + int(timeout_s * 1000.0)
	while not cond.call():
		if Time.get_ticks_msec() >= end:
			return false
		await frame()
	return true


# --- the run ---------------------------------------------------------------------------------

func run() -> void:
	main = MainScene.instantiate()
	main.saves_root = out.path_join("saves")
	main.settings_path = out.path_join("shell.cfg")
	main.quit_hook = func(): pass
	root.add_child(main)
	await process_frame
	session = main.session
	view = main.world_view
	hud = main.colony
	_add_cursor()
	await _park_os_mouse()
	say("loading %s" % load_dir)
	session.load(load_dir)
	if not await until(func(): return int(session.status()["generation"]) > 0 and not main.overlay_open(), 300.0):
		say("FAIL load: %s" % session.status())
		return finish(1)
	await until(func(): return int(view.get("frames_shown")) > 0, 120.0)
	session.set_speed(float(plan.get("speed", 1.0)))
	session.resume()
	var s = session.query("summary", null)
	if s is Dictionary and s.has("voxel_m"):
		voxel_m = float(s["voxel_m"])
	say("loaded: %s" % JSON.stringify(session.query("clock", null)))

	# Colony mode by the dev toggle (Shift + backquote) so the free camera is on before anyone lands.
	_key(KEY_QUOTELEFT, true)
	await until(func(): return hud.active and bool(view.get("frame_free")), 120.0)
	site = _anchor(plan.get("site", [40.0, 4.0, 6.0]))
	if site.is_empty():
		site = _anchor(plan.get("site_fallback", [40.0, 4.0, 6.0]))
	say("site %s (pack %s)" % [JSON.stringify(site), JSON.stringify(_pack())])
	var cam: Dictionary = plan.get("camera", {})
	view.set_focus(_vox(site))
	view.renderer.free_orbit(float(cam.get("yaw", 0.0)), float(cam.get("pitch", 0.0)))
	if cam.has("zoom"):
		view.renderer.free_zoom(float(cam["zoom"]))
	await frames(20)

	# The video starts as the colonists land: the dev menu's spawn at the camera's focus.
	spawn_tick = tick
	_start_video()
	_key(KEY_QUOTELEFT)
	await frames(4)
	await still("dev", _rect_box(hud.dev_menu, 40))
	# The dev menu's spawn edit at the site; up or down a metre at a time until it finds ground.
	for dy in [0.0, 1.0, -1.0, 2.0, -2.0, 3.0, 4.0]:
		var r = await send_edit(Dev.spawn_payload([site[0], site[1] + dy, site[2]], int(plan.get("colonists", 6))))
		say("spawn at y %+.0f m: %s" % [dy, JSON.stringify(r)])
		if r is Dictionary and bool(r.get("ok", false)):
			break
	await wait_sim(1.0)
	_key(KEY_QUOTELEFT)

	var steps: Array = plan.get("steps", [])
	for st in steps:
		var at := float(st.get("t", 0.0))
		while sim_t() < at and not _done:
			await frame()
			await _auto_stills()
		if _done:
			break
		busy = true
		await _step(st)
		busy = false
	while not _done:
		await frame()
		await _auto_stills()
	finish(0)


func finish(code: int) -> void:
	_stop_video()
	_write_json("events.json", {"events": events, "spawn_tick": spawn_tick, "end_tick": tick})
	_write_json("marks.json", {"marks": marks, "boxes": boxes, "live": true,
		"colonists": {}})
	say("finished (%d frames, %d events)" % [frames_written, events.size()])
	quit(code)


# --- steps -----------------------------------------------------------------------------------

func _step(st: Dictionary) -> void:
	var what := str(st.get("do", ""))
	say("step %s" % JSON.stringify(st))
	match what:
		"arm":
			if not hud.brush.armed:
				_key(KEY_B)
		"disarm":
			if hud.brush.armed:
				_key(KEY_B)
		"radius":
			var n := int(st.get("n", 1))
			while hud.brush.radius != n:
				_key(KEY_BRACKETRIGHT if hud.brush.radius < n else KEY_BRACKETLEFT)
				await frame()
		"stroke":
			await _stroke(st)
		"click_animal":
			await _click_animal(st)
		"hover_state":
			await _hover_state(str(st.get("state", "")), float(st.get("hold", 3.0)), str(st.get("still", "")))
		"hover_order":
			await _hover_order(st)
		"click_log":
			await _click_log(int(st.get("index", -1)))
		"follow":
			await _click_chip(int(st.get("index", 0)))
		"focus":
			var a := _anchor(st["at"])
			if not a.is_empty():
				view.set_focus(_vox(a))
		"orbit":
			view.renderer.free_orbit(float(st.get("yaw", 0.0)), float(st.get("pitch", 0.0)))
		"zoom":
			view.renderer.free_zoom(float(st.get("f", 1.0)))
		"still":
			if str(st["name"]) == "rest":
				boxes["bar"] = _bar_box()
			await still(str(st["name"]), _named_box(str(st.get("box", "full"))))
		"pointer":
			await _move_to(Vector2(st["at"][0], st["at"][1]), float(st.get("dur", 0.5)))
		"pointer_off":
			_motion(Vector2(-1, -1))
		"wait":
			await wait_sim(float(st.get("s", 1.0)))
		"jobs_at":
			# ORDERS-UI-LIVE-4: what `jobs_at` says of named stands (the stand found by its id).
			var c := _vox(site).floor()
			for id in st.get("stands", []):
				var r = await ask("jobs_at", {"cell": [int(c.x), int(c.y), int(c.z)], "animal": -1, "stand": int(id), "face": -1})
				say("jobs_at {stand %d}: %s" % [int(id), JSON.stringify(r)])
		_:
			say("unknown step %s" % what)


## A brush stroke along `path` (metres): press at its first point, out through the ring
## toward `job` when the ring opens, then along the path over `dur` sim seconds, release.
func _stroke(st: Dictionary) -> void:
	var path: Array = []
	for p in st.get("path", []):
		var a := _anchor(p)
		if not a.is_empty():
			path.append(a)
	if st.has("find"):
		var find: Dictionary = st["find"].duplicate()
		find["ring"] = bool(st.get("ring", false))
		path = await _find_targets(find, str(st.get("job", "")))
		if path.is_empty() and find["ring"]:
			say("no plant offering a ring near the targets: a plain stroke instead")
			find["ring"] = false
			st = st.duplicate()
			st["ring"] = false
			path = await _find_targets(find, str(st.get("job", "")))
	if path.is_empty():
		say("SKIP stroke: no targets")
		return
	var meta: Array = _target_meta.duplicate() if st.has("find") else []
	# ORDERS-UI-LIVE-3: the camera on the targets first, near the picture's middle and close in.
	var mid := _middle(path)
	# ORDERS-UI-LIVE-4: a crown stroke looks up the tree (`aim_up_m`: its crown above the roots).
	mid[1] += float(st.get("find", {}).get("aim_up_m", 0.0))
	await _aim_clear(path, mid, _span(path))
	if not hud.brush.armed:
		_key(KEY_B)
	# Press where the pick offers the job: near each target in turn, the pointer searches a few
	# pixels round its projection (a crown in front or a gap can hide it), as a player would.
	var p0 := Vector2(-1, -1)
	var want_job := str(st.get("job", ""))
	for i in mini(path.size(), 4):
		var q := _project(path[i])
		if q.x < 0.0:
			continue
		await _move_to(q, 0.6)
		var tm: Dictionary = meta[i] if i < meta.size() else {}
		p0 = await _seek(q, want_job, 2 if bool(st.get("ring", false)) else 1, tm)
		if p0.x >= 0.0:
			path = path.slice(i)
			path[0] = null
			break
	if p0.x < 0.0:
		say("SKIP stroke: no %s under the pointer near its targets" % want_job)
		return
	_button(MOUSE_BUTTON_LEFT, true, p0)
	await frames(2)
	# The press asks `jobs_at` and the brush is ASKING until the sim answers (frames go by).
	await until(func(): return hud.brush.state != Brush.State.ASKING, 5.0)
	if hud.brush.state == Brush.State.IDLE:
		say("SKIP stroke: the press found no job (hint %s)" % hud.brush.hint)
		_button(MOUSE_BUTTON_LEFT, false, p0)
		return
	if hud.brush.state == Brush.State.RING:
		var jobs: Array = hud.brush.ring_jobs
		var want := str(st.get("job", jobs[0]))
		var i := maxi(jobs.find(want), 0)
		var dir := Brush.ring_direction(i, jobs.size())
		await _move_to(p0 + dir * Look.RING_PICK_PX * 0.5, 0.4)
		if st.has("ring_still"):
			await still(str(st["ring_still"]), _box_round(p0, 640, 360))
		await wait_sim(float(st.get("ring_hold", 0.5)))
		await _move_to(p0 + dir * (Look.RING_PICK_PX + 12.0), 0.3)
	if hud.brush.state != Brush.State.PAINTING:
		say("SKIP stroke: no job here (hint %s, jobs_at %s)" % [hud.brush.hint, JSON.stringify(hud.brush.target)])
		_button(MOUSE_BUTTON_LEFT, false, pointer)
		return
	var dur := float(st.get("dur", 3.0))
	var start := tick
	var shot := false
	var press_at := p0
	while true:
		var f := clampf((tick - start) / (dur * TICK_HZ), 0.0, 1.0)
		var p := _along(path, f, press_at)
		if p.x >= 0.0:
			_motion(p)
		# Mid-stroke, at a moment no order card is open over it (the pointer crosses marks).
		if not shot and f >= 0.4 and st.has("still") and (not hud.card.visible or f >= 1.0):
			shot = true
			await still(str(st["still"]), _box_round(pointer, 640, 360))
		if f >= 1.0:
			break
		await frame()
	await frames(2)
	_button(MOUSE_BUTTON_LEFT, false, pointer)
	await frames(2)
	await _brush_settled()
	say("stroke sent %s -> %s (ticket %d %s)" % [JSON.stringify(hud.brush.last_payload).left(300), JSON.stringify(hud.brush.last_reply).left(200),
		hud.brush.last_ticket, hud.brush.last_state])
	if want_job == "fell":
		await _fell_evidence(hud.brush.last_payload, hud.brush.last_reply)


## ORDERS-UI-LIVE-5 (BRUSH-TARGET): what grew round a fell stroke against what it marked: the
## plants the session's pick finds within the stroke's reach (its cells' spread plus the brush
## radius, from their middle), by species, and the stroke's fell orders' count.
func _fell_evidence(payload: Dictionary, reply) -> void:
	var op: Dictionary = payload.get("colony", {})
	var cells: Array = op.get("at", [])
	if cells.is_empty():
		return
	var mid := Vector3.ZERO
	for c in cells:
		mid += Vector3(c[0], c[1], c[2])
	mid /= cells.size()
	var reach := 0.0
	for c in cells:
		reach = maxf(reach, Vector2(c[0] - mid.x, c[2] - mid.z).length())
	var radius_m := (reach + float(op.get("radius", 0)) + 1.0) * voxel_m
	var sent = await send_edit({"op": "pick", "x_m": (mid.x + 0.5) * voxel_m, "y_m": (mid.y + 0.5) * voxel_m, "z_m": (mid.z + 0.5) * voxel_m, "radius_m": radius_m})
	var by_species := {}
	var picked = sent.get("picked") if sent is Dictionary else null
	if picked is Dictionary:
		for p in picked.get("plants", []):
			var sp := str(p.get("species", "?"))
			by_species[sp] = int(by_species.get(sp, 0)) + 1
	var n := int(reply.get("count", 0)) if reply is Dictionary else -1
	say("fell stroke evidence: %d fell orders; plants within %.1f m of its middle: %s; stands named %s" % [n, radius_m,
		JSON.stringify(by_species), JSON.stringify(op.get("stands", []))])


## Search a few pixels round `q` for a point whose pick offers `job` (`jobs_at` on the pick, as
## the press will ask); the point, or (−1, −1).
## The pick is asked as the brush's press asks it (PICK-STAND: with the pick's `stand` and
## `face`). `tm` (from `_find_targets`): `stand` (that stand's id: the pick must name it),
## `root_y` (its root cell's y), `crown` (the pick's cell must stand at least 2 cells above the
## root: the press lands on the crown), `vine` (the reply's target must be the vine).
func _seek(q: Vector2, job: String, min_jobs := 1, tm := {}) -> Vector2:
	var offsets := [Vector2.ZERO]
	var crown := bool(tm.get("crown", false))
	if not crown:
		for r in [10.0, 22.0]:
			for k in 6:
				offsets.append(Vector2.from_angle(TAU * k / 6.0) * r)
	# Up the screen too: a stand's crown stands above its root cell, a vine climbs its wall.
	for k in (24 if crown or bool(tm.get("vine", false)) or not tm.get("species", []).is_empty() else 4):
		for dx in ([0.0, -14.0, 14.0] if crown else [0.0]):
			offsets.append(Vector2(dx, -24.0 * (k + 1)))
	var want_stand := int(tm.get("stand", -1))
	var species: Array = tm.get("species", [])
	for off in offsets:
		var at: Vector2 = q + off
		# ORDERS-UI-LIVE-5: never press on a mark (its hover card would cover the stroke's shot).
		if _on_mark(at):
			say("seek %s: on a mark, skipped" % JSON.stringify(at.round()))
			continue
		_motion(at)
		# ORDERS-UI-LIVE-4: the pick is a frame or more behind the pointer; capture 3's second vine
		# press went where a stale pick (983, 515) said gather while the pointer was at (810, 683).
		var pick: Dictionary = await _fresh_pick(at)
		var cell = pick.get("cell")
		var stand := int(pick.get("stand", -1))
		var line := "seek pick %s: stand %d kind %s cell %s animal %d" % [JSON.stringify(at.round()), stand, str(pick.get("kind", "-")),
			JSON.stringify(Brush._cell(cell)) if cell != null else "sky", int(pick.get("animal", -1))]
		if pick.is_empty() or pick.get("stale", false):
			say(line + " -> no fresh pick")
			continue
		if cell == null and int(pick.get("animal", -1)) < 0:
			say(line + " -> sky")
			continue
		if crown and (cell == null or int(Brush._cell(cell)[1]) < int(tm.get("root_y", 0)) + 2):
			say(line + " -> below the crown (root y %d)" % int(tm.get("root_y", 0)))
			continue
		var other := want_stand >= 0 and stand != want_stand
		if other and (stand < 0 or species.is_empty()):
			say(line + " -> not stand %d" % want_stand)
			continue
		var args := {"cell": Brush._cell(cell) if cell != null else [-1, -1, -1], "animal": int(pick.get("animal", -1)),
			"stand": stand, "face": int(pick.get("face", -1)) if cell != null else -1}
		var r = await ask("jobs_at", args)
		if not (r is Dictionary) or not (job in r.get("jobs", [])) or r.get("jobs", []).size() < min_jobs:
			say(line + " -> jobs_at %s" % JSON.stringify(r))
			continue
		# Another stand under the pointer serves when it is one of the stroke's species (a
		# neighbour's crown in front): the press paints what the player points at.
		if other and not species.has(str(r.get("species", "")).to_lower()):
			say(line + " -> not stand %d, and a %s" % [want_stand, r.get("species", "?")])
			continue
		if bool(tm.get("vine", false)) and str(r.get("target", "")) != "vine":
			say(line + " -> jobs_at %s (not the vine)" % JSON.stringify(r))
			continue
		say("seek: %s at %s (pick %s)" % [JSON.stringify(r), JSON.stringify(at), JSON.stringify(pick)])
		return at
	return Vector2(-1, -1)


## ORDERS-UI-LIVE-5 (capture 4's animal clicks read `pick {}`): up to `max_frames` frames with
## the pointer held on animal `id` (moved only when its body moves on screen), one line per
## frame: whether the camera moved since the last frame, the frames since the camera was last
## seen moving and since the pointer last moved, the pick (fresh: its `at` is the pointer's;
## empty: {}), the view's own pointer (`_mouse`), the control under the pointer and the order
## card. Then one outcome line: the frames from the pointer's last move and from the camera's
## stop to the first fresh reading. Returns the first fresh reading naming `id`, else the
## last reading read (`{}` included).
func _pick_trace(label: String, id: int, max_frames := 30) -> Dictionary:
	var cam_prev := JSON.stringify(view.renderer.free_camera())
	var since_cam := 0
	var since_move := 0
	var first_fresh := -1
	var first_fresh_cam := -1
	var first_fresh_move := -1
	var empties := 0
	var pick: Dictionary = {}
	for i in max_frames:
		var p: Vector2 = view.animal_screen(id)
		if p.x >= 0.0 and p.distance_to(pointer) >= 0.5:
			_motion(p)
			since_move = 0
		await frame()
		var cam := JSON.stringify(view.renderer.free_camera())
		if cam != cam_prev:
			since_cam = 0
		cam_prev = cam
		pick = view.free_pick()
		var pa = pick.get("at")
		var fresh: bool = pa != null and Vector2(pa).distance_to(pointer.floor()) <= 1.5
		if pick.is_empty():
			empties += 1
		var under = root.gui_get_hovered_control()
		say("pick trace %s frame %d: camera %s (still %d frames), pointer %s (still %d frames), pick %s%s, view mouse %s, display cursor %s, under %s, card %s, frames shown %d" % [
			label, i, "moved" if since_cam == 0 else "still", since_cam, JSON.stringify(pointer.round()), since_move,
			"fresh " if fresh else ("EMPTY " if pick.is_empty() else "stale "), JSON.stringify(pick),
			JSON.stringify(view.get("_mouse")), JSON.stringify(root.get_mouse_position().round()),
			str(under.get_path()) if under != null else "none",
			("order %d at %s" % [hud.card_id, JSON.stringify(hud.card.get_global_rect())]) if hud.card.visible else "hidden",
			int(view.get("frames_shown"))])
		if fresh and first_fresh < 0:
			first_fresh = i
			first_fresh_cam = since_cam
			first_fresh_move = since_move
		if fresh and int(pick.get("animal", -1)) == id and i >= 1:
			say("pick trace %s: fresh at frame %d (%d frames after the pointer's last move, %d after the camera's last move), names %d" % [
				label, i, first_fresh_move, first_fresh_cam, id])
			return pick
		since_cam += 1
		since_move += 1
	say("pick trace %s: no fresh reading naming %d in %d frames (first fresh at frame %s, %d empty readings); last %s" % [
		label, id, max_frames, str(first_fresh) if first_fresh >= 0 else "never", empties, JSON.stringify(pick)])
	return pick if pick.is_empty() or int(pick.get("animal", -1)) != id else {}


## The pick for pointer `at` once it has landed (its `at` within a pixel and a half), bounded;
## the last one read, marked `stale`, when none lands in time.
func _fresh_pick(at: Vector2, max_frames := 20) -> Dictionary:
	var pick: Dictionary = {}
	for i in max_frames:
		await frame()
		pick = view.free_pick()
		var p = pick.get("at")
		if p != null and Vector2(p).distance_to(at.floor()) <= 1.5 and i >= 1:
			return pick
	pick = pick.duplicate()
	pick["stale"] = true
	return pick


## Targets for a stroke: the plants the session's pick finds within `radius_m` of `near` whose
## `jobs_at` allows `job`, nearest first, at most `max`, ordered along x (metres, their sites).
func _find_targets(f: Dictionary, job: String) -> Array:
	var c := _anchor(f.get("near", {"near": "site"}))
	if c.is_empty():
		return []
	var sent = await send_edit({"op": "pick", "x_m": c[0], "y_m": c[1], "z_m": c[2], "radius_m": float(f.get("radius_m", 6.0))})
	var picked = sent.get("picked") if sent is Dictionary else null
	var vines_only := bool(f.get("vine", false))
	# ORDERS-UI-LIVE-4: `species` (code names) keeps the stroke on those plants (capture 3's
	# "tree" strokes landed on velvetpad and springturf mats, a voxel high: no crown to press);
	# `min_wood` drops saplings. A ring wants two jobs, which a vine (gather only) never offers.
	var species: Array = f.get("species", [])
	var min_wood := float(f.get("min_wood", 0.0))
	var plants: Array = []
	if picked is Dictionary and not vines_only:
		for p in picked.get("plants", []):
			if not species.is_empty() and not species.has(str(p.get("species", ""))):
				continue
			if float(p.get("wood", 0.0)) < min_wood:
				continue
			plants.append(p)
	if picked is Dictionary and (vines_only or (species.is_empty() and not bool(f.get("ring", false)))):
		for v in picked.get("vines", []):
			plants.append({"site": v["root"], "distance_m": v.get("distance_m", 0.0), "vine": true})
	plants.sort_custom(func(a, b): return float(a.get("distance_m", 0.0)) < float(b.get("distance_m", 0.0)))
	var found := []
	for p in plants:
		if float(p.get("distance_m", 0.0)) < float(f.get("min_m", 0.0)):
			continue
		var site_cell: Dictionary = p["site"]
		var cell := [int(site_cell["x"]), int(site_cell["y"]), int(site_cell["z"])]
		var tm := {"root_y": cell[1], "crown": bool(f.get("crown", false))}
		if bool(p.get("vine", false)):
			# A vine's jobs are asked at its faces, which only the live pick finds (`_seek`).
			tm["vine"] = true
		else:
			tm["stand"] = int(p.get("id", -1))
			tm["species"] = species
			var r = await ask("jobs_at", {"cell": cell, "animal": -1, "stand": int(p.get("id", -1)), "face": -1})
			say("jobs_at {stand %d} (%s, wood %.2f, root %s): %s" % [int(p.get("id", -1)), p.get("species", "?"), float(p.get("wood", 0.0)), JSON.stringify(cell), JSON.stringify(r)])
			if not (r is Dictionary) or not (job in r.get("jobs", [])):
				continue
			# A ring stroke wants a plant with more than one job (the ring opens on the press).
			if bool(f.get("ring", false)) and r.get("jobs", []).size() < 2:
				continue
		var m := [(cell[0] + 0.5) * voxel_m, (cell[1] + 1.0) * voxel_m, (cell[2] + 0.5) * voxel_m]
		# Kept within `span_m` of the nearest, so one close view holds the whole stroke.
		if not found.is_empty() and Vector3(m[0], m[1], m[2]).distance_to(Vector3(found[0]["m"][0], found[0]["m"][1], found[0]["m"][2])) > float(f.get("span_m", 5.0)):
			continue
		found.append({"m": m, "tm": tm})
		if found.size() >= int(f.get("max", 3)):
			break
	found.sort_custom(func(a, b): return a["m"][0] < b["m"][0])
	var out := found.map(func(x): return x["m"])
	_target_meta = found.map(func(x): return x["tm"])
	say("targets for %s near %s: %s" % [job, JSON.stringify(c), JSON.stringify(found)])
	return out


## A click on an animal (armed: a hunt by `jobs_at`): by `id`, or the nearest on screen of
## `species` (code ids, one or a list) to `near` (metres x, z; or "colonists": their middle).
func _click_animal(st: Dictionary) -> void:
	var ids: Array = [int(st["id"])] if st.has("id") else []
	if ids.is_empty():
		var sp = st.get("species", "")
		ids = _animals_by_distance(sp if sp is Array else [sp], _near(st.get("near", null)), false)
	if ids.is_empty():
		say("SKIP click: no %s on screen" % st.get("species", "animal"))
		return
	if not hud.brush.armed:
		_key(KEY_B)
	var tried := []
	for id in ids.slice(0, int(st.get("tries", 8))):
		# ORDERS-UI-LIVE-3: the camera on the animal first, close in, so its body covers many pixels.
		var at := _animal_m(id)
		if at.is_empty():
			continue
		tried.append(id)
		await _aim(at)
		var p: Vector2 = view.animal_screen(id)
		if p.x < 0.0 or p.y < 0.0 or p.x > 1920.0 or p.y > 1080.0:
			say("click: animal %d off screen after the aim (%s)" % [id, JSON.stringify(p)])
			continue
		await _move_to(p, 0.6)
		# Keep the pointer on it while the pick lands (it may walk). ORDERS-UI-LIVE-4: only an
		# animal the pick names is clicked (on screen, unoccluded); what the pick saw instead is
		# logged with where the animal is (in the den, behind terrain, under a crown).
		# ORDERS-UI-LIVE-5: every frame of the wait is logged (`_pick_trace`), and the click goes
		# only on a fresh reading (the pick's `at` is the pointer's) that names the animal.
		var pick: Dictionary = await _pick_trace("click %d" % id, id)
		var held: bool = not pick.is_empty() and int(pick.get("animal", -1)) == id
		if not held:
			say("click: animal %d is not under the pointer's pick: animal at %s m (state %s), pointer %s; pick %s" % [id,
				JSON.stringify(_animal_m(id)), _animal_state(id), JSON.stringify(p), JSON.stringify(pick)])
			continue
		if st.has("still"):
			await still(str(st["still"]), _box_round(pointer, 640, 360))
		_button(MOUSE_BUTTON_LEFT, true, pointer)
		await frames(2)
		_button(MOUSE_BUTTON_LEFT, false, pointer)
		await frames(2)
		await _brush_settled()
		say("click on %d sent %s -> %s (hint %s)" % [id, JSON.stringify(hud.brush.last_payload), JSON.stringify(hud.brush.last_reply).left(200), hud.brush.hint])
		return
	say("SKIP click: none of %s could be picked" % JSON.stringify(tried))


## A place in metres: `[x, y, z]`, or `{"near": "site" | "pack" | "colonists", "d": [dx, dy, dz]}`
## (the pack: the Veilhounds' middle, found by their pack); [] when its anchor is not there.
func _anchor(spec) -> Array:
	if spec is Array:
		return [float(spec[0]), float(spec[1]), float(spec[2])]
	if not (spec is Dictionary):
		return []
	var base: Array = []
	match str(spec.get("near", "")):
		"site": base = site
		"pack": base = _pack()
		"colonists":
			var c = _near("colonists")
			if c is Array:
				base = [c[0], site[1] if not site.is_empty() else 4.0, c[1]]
	if base.is_empty():
		return []
	var d: Array = spec.get("d", [0, 0, 0])
	return [base[0] + float(d[0]), base[1] + float(d[1]), base[2] + float(d[2])]


## The Veilhound pack's middle (metres), from the animals with a pack; [] when there is none.
func _pack() -> Array:
	var rows = session.query("animals", null)
	var sum := Vector3.ZERO
	var n := 0
	if rows is Array:
		for a in rows:
			if a.get("pack") != null and str(a.get("state", "")) != "dead":
				sum += Vector3(float(a["x_m"]), float(a["y_m"]), float(a["z_m"]))
				n += 1
	if n == 0:
		return []
	sum /= n
	return [sum.x, sum.y, sum.z]


func _near(near) -> Variant:
	if near is Dictionary:
		var a := _anchor(near)
		return [a[0], a[2]] if not a.is_empty() else null
	if str(near) != "colonists":
		return near
	var sum := Vector2.ZERO
	var n := 0
	for c in hud.reply.get("colonists", []):
		if c.get("at") is Array:
			sum += Vector2(float(c["at"][0]), float(c["at"][2]))
			n += 1
	return [sum.x / n, sum.y / n] if n > 0 else null


## On-screen animals of `species` (code ids; "pack" for any pack member), nearest to `near`
## (metres x, z) first.
func _animals_by_distance(species: Array, near, on_screen := true) -> Array:
	var rows = session.query("animals", null)
	if not (rows is Array):
		return []
	var found := []
	for a in rows:
		var wanted := species.has(str(a.get("species", ""))) or (species.has("pack") and a.get("pack") != null)
		if not wanted or str(a.get("state", "")) == "dead":
			continue
		var q: Vector2 = view.animal_screen(int(a["id"]))
		if on_screen and (q.x < 60.0 or q.y < 140.0 or q.x > 1860.0 or q.y > 1020.0):
			continue
		var d := 0.0
		if near is Array:
			d = Vector2(float(a["x_m"]) - float(near[0]), float(a["z_m"]) - float(near[1])).length()
		found.append([d, int(a["id"])])
	found.sort_custom(func(x, y): return x[0] < y[0])
	return found.map(func(x): return x[1])


## The glyph (HUD mark) of an order or colonist in `state`, as a HUD-local point, or (−1, −1).
func _glyph_of(state: String, only := "") -> Vector2:
	var k := _glyph_key(state, only)
	return _glyph_at(k) if k != "" else Vector2(-1, -1)


## The key of a visible on-screen mark in `state` (`only`: that key alone), or "".
func _glyph_key(state: String, only := "") -> String:
	for k in hud._glyphs:
		if only != "" and k != only:
			continue
		var l: Label = hud._glyphs[k]
		if l.visible and str(l.get_meta("state", "")) == state:
			var c := l.position + l.size * 0.5
			if c.x > 40 and c.y > 120 and c.x < 1880 and c.y < 1040:
				return k
	return ""


func _glyph_at(k: String) -> Vector2:
	var l: Label = hud._glyphs[k]
	return hud.get_global_transform() * (l.position + l.size * 0.5)


## ORDERS-UI-LIVE-4: a card pinned open (by a click on a mark) stays over every later shot;
## unpin it the player's way: disarm the brush (Esc would disarm first), then Esc.
func _unpin() -> void:
	if hud.pinned < 0:
		return
	if hud.brush.armed:
		_key(KEY_B)
		await frames(2)
	_key(KEY_ESCAPE)
	await frames(3)
	say("unpinned the card (pinned now %d)" % hud.pinned)


## ORDERS-UI-LIVE-4: a mark shot is labelled with what it shows, or not taken: the pointer's
## hover is the mark `key`, the mark is still in `state` and the card, if open, is that order's.
func _shows(key: String, state: String) -> String:
	if str(hud.hovered.get("key", "")) != key:
		return "the hover is on %s, not %s" % [hud.hovered.get("key", "nothing"), key]
	if not hud._glyphs.has(key) or str(hud._glyphs[key].get_meta("state", "")) != state:
		return "mark %s is %s now" % [key, hud._glyphs[key].get_meta("state", "gone") if hud._glyphs.has(key) else "gone"]
	if hud.card.visible and key.begins_with("d") and hud.card_id != int(key.substr(1)):
		return "the card shows order %d" % hud.card_id
	return ""


func _hover_state(state: String, hold: float, name: String, only := "") -> bool:
	var key := _glyph_key(state, only)
	if key == "":
		say("SKIP hover: no %s mark on screen" % state)
		return false
	if hud.brush.armed:
		_key(KEY_B)
	await _unpin()
	var p := _glyph_at(key)
	await _move_to(p, 0.5)
	await frames(4)
	p = _glyph_at(key) if hud._glyphs.has(key) else p
	if name != "":
		var why := _shows(key, state)
		if why != "":
			say("SKIP shot %s: %s" % [name, why])
			return false
		await still(name, _hover_box(p))
		marks[state] = [p.x, p.y]
		say("shot %s: mark %s in %s" % [name, key, state])
	await wait_sim(hold)
	return true


## Hover an order's mark (the newest, or `id`) to open its card; `dots` presses + or - that
## many times while hovering (the priority edit).
## The crop for a hovered mark: the mark with whatever its hover opened (the hover line, the
## card), padded and widened to 16:9 round them, so the panel shows the mark and its line
## rather than whatever lies to its lower right.
func _hover_box(p: Vector2) -> Array:
	var r := Rect2(p - Vector2(40, 40), Vector2(80, 80))
	for c in [hud.tip, hud.card]:
		if c != null and c.visible:
			r = r.merge(c.get_global_rect())
	r = r.grow(48)
	var w := maxf(r.size.x, r.size.y * 16.0 / 9.0)
	var h := w * 9.0 / 16.0
	return _box_round(r.get_center(), mini(int(w), 1920), mini(int(h), 1080))


func _hover_order(st: Dictionary) -> void:
	var key := ""
	var best := -1
	for k in hud._glyphs:
		if not str(k).begins_with("d") or not hud._glyphs[k].visible:
			continue
		var id := int(str(k).substr(1))
		if st.has("id") and id != int(st["id"]):
			continue
		if id > best:
			best = id
			key = k
	if key == "":
		say("SKIP hover_order: no order mark on screen")
		return
	if hud.brush.armed:
		_key(KEY_B)
	await _unpin()
	var l: Label = hud._glyphs[key]
	var p: Vector2 = hud.get_global_transform() * (l.position + l.size * 0.5)
	await _move_to(p, 0.5)
	await frames(4)
	var dots := int(st.get("dots", 0))
	for i in absi(dots):
		_key(KEY_EQUAL if dots > 0 else KEY_MINUS)
		await wait_sim(0.6)
	await frames(4)
	if st.has("still"):
		var id := int(key.substr(1))
		if not hud.card.visible or hud.card_id != id:
			say("SKIP shot %s: hovering order %d, the card shows %s" % [st["still"], id, str(hud.card_id) if hud.card.visible else "nothing"])
		else:
			var r: Rect2 = hud.card.get_global_rect().merge(Rect2(p - Vector2(30, 30), Vector2(60, 60)))
			await still(str(st["still"]), _rect_pad(r, 60))
			say("shot %s: order %d's card" % [st["still"], id])
	await wait_sim(float(st.get("hold", 2.0)))
	# ORDERS-UI-LIVE-4: never leave a card pinned over the shots after this one.
	await _unpin()


func _click_log(index: int) -> void:
	var rows: Array = hud.log_rows.get_children()
	if rows.is_empty():
		say("SKIP click_log: empty log")
		return
	var row: Control = rows[clampi(index if index >= 0 else rows.size() + index, 0, rows.size() - 1)]
	var p := row.get_global_rect().get_center()
	await _move_to(p, 0.5)
	await frames(3)
	_button(MOUSE_BUTTON_LEFT, true, p)
	await frames(2)
	_button(MOUSE_BUTTON_LEFT, false, p)
	await frames(2)


func _click_chip(index: int) -> void:
	var chips: Array = hud.rail_rows.get_children()
	if chips.is_empty():
		say("SKIP follow: no colonist rows")
		return
	var chip: Control = chips[clampi(index, 0, chips.size() - 1)]
	var p := chip.get_global_rect().get_center()
	await _move_to(p, 0.5)
	await frames(3)
	_button(MOUSE_BUTTON_LEFT, true, p)
	await frames(2)
	_button(MOUSE_BUTTON_LEFT, false, p)
	await frames(2)


## Between steps: the first time an order or colonist shows one of the four states on screen,
## hover its mark and save the still (the shell's sheet has one panel per state).
## The impossible order's mark, shot on its event: the camera to the order's place, then a
## hover on its own mark while it still says impossible (or a SKIP saying what it says).
func _shoot_impossible() -> void:
	var e := _impossible
	_impossible = {}
	_impossible_tries += 1
	var key := "d%d" % int(e["order"])
	if e.get("at") is Array:
		await _aim(e["at"])
	await frames(6)
	if hud.brush.armed:
		_key(KEY_B)
	if await _hover_state(Log.IMPOSSIBLE, 1.5, "mark-impossible", key):
		shot_states[Log.IMPOSSIBLE] = true
	else:
		# Its event key is seen; a later impossible event (another order) tries again.
		say("impossible: order %d's mark (%s) not shot (try %d of 4)" % [int(e["order"]),
			hud._glyphs[key].get_meta("state", "?") if hud._glyphs.has(key) else "no mark", _impossible_tries])


func _auto_stills() -> void:
	if busy or not bool(plan.get("auto_stills", true)) or spawn_tick < 0:
		return
	if not _impossible.is_empty():
		busy = true
		await _shoot_impossible()
		busy = false
		return
	for state in Log.FOUR:
		if shot_states.has(state):
			continue
		if _glyph_of(state).x < 0.0:
			continue
		busy = true
		var keep := pointer
		# A shot taken, or three honest refusals (SKIP lines say why), and the state is done.
		_state_tries[state] = int(_state_tries.get(state, 0)) + 1
		if await _hover_state(state, 1.5, "mark-" + state) or int(_state_tries[state]) >= 3:
			shot_states[state] = true
		if keep.x >= 0.0:
			await _move_to(keep, 0.4)
		else:
			_motion(Vector2(-1, -1))
		busy = false
		return


# --- input -----------------------------------------------------------------------------------

func _key(code: Key, shift := false) -> void:
	for pressed in [true, false]:
		var e := InputEventKey.new()
		e.physical_keycode = code
		e.keycode = code
		e.shift_pressed = shift
		e.pressed = pressed
		root.push_input(e)


## ORDERS-UI-LIVE-5: the drive's pointer is pushed events; the display's own cursor (Xvfb's,
## at the screen's middle unless moved) is what `get_global_mouse_position` reads, and the
## HUD keeps an order card open while that cursor is on it (`colony_hud.gd` `_place_card`).
## Capture 4's "butcher order 2" card opened over the middle at t 30 and stayed there to the
## end, so every click aimed at the middle (the hound clicks at (960, 531)) landed on the
## card and the view read no pick (`{}`). The drive parks that cursor in the corner, clear of
## anything that opens, and never moves it again (a warp per motion would arrive late, as a
## stale motion event).
func _park_os_mouse() -> void:
	say("display cursor reads %s before parking" % JSON.stringify(root.get_mouse_position()))
	Input.warp_mouse(OS_MOUSE_PARK)
	await frames(2)
	say("display cursor parked at %s (reads %s)" % [JSON.stringify(OS_MOUSE_PARK), JSON.stringify(root.get_mouse_position())])


func _motion(p: Vector2) -> void:
	var e := InputEventMouseMotion.new()
	e.position = p
	e.global_position = p
	e.relative = p - pointer if pointer.x >= 0.0 and p.x >= 0.0 else Vector2.ZERO
	e.button_mask = buttons
	pointer = p
	if p.x >= 0.0:
		root.push_input(e)
	cursor.queue_redraw()


func _button(b: MouseButton, pressed: bool, p: Vector2) -> void:
	var e := InputEventMouseButton.new()
	e.button_index = b
	e.pressed = pressed
	e.position = p
	e.global_position = p
	if pressed:
		buttons |= (1 << (b - 1))
	else:
		buttons &= ~(1 << (b - 1))
	e.button_mask = buttons
	root.push_input(e)


## Glide the pointer to `p` over `dur` sim seconds.
func _move_to(p: Vector2, dur: float) -> void:
	var from := pointer if pointer.x >= 0.0 else Vector2(960, 700)
	var start := tick
	while true:
		var f := clampf((tick - start) / maxf(dur * TICK_HZ, 1.0), 0.0, 1.0)
		_motion(from.lerp(p, f * f * (3.0 - 2.0 * f)))
		if f >= 1.0:
			break
		await frame()


func _add_cursor() -> void:
	var layer := CanvasLayer.new()
	layer.layer = 128
	root.add_child(layer)
	cursor = Control.new()
	cursor.mouse_filter = Control.MOUSE_FILTER_IGNORE
	cursor.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	cursor.draw.connect(func():
		if pointer.x < 0.0:
			return
		# A plain arrow for the capture only (Xvfb draws no cursor): where the player points.
		var pts := PackedVector2Array([Vector2(0, 0), Vector2(0, 22), Vector2(6, 17), Vector2(10, 26), Vector2(14, 24), Vector2(10, 15), Vector2(17, 15)])
		for i in pts.size():
			pts[i] += pointer
		cursor.draw_colored_polygon(pts, Color(1, 1, 1, 0.95))
		pts.append(pts[0])
		cursor.draw_polyline(pts, Color(0, 0, 0, 0.9), 1.5, true))
	layer.add_child(cursor)


# --- geometry --------------------------------------------------------------------------------

## ORDERS-UI-LIVE-3: aim the free camera at `m` (metres) before a pick: the focus on it and the
## zoom at the plan's `aim_zoom_m` (the camera's distance, metres; widened to hold `span_m`),
## then frames until the newest picture shows it near the middle (bounded).
func _aim(m: Array, span_m := 0.0) -> void:
	var want := maxf(float(plan.get("aim_zoom_m", 9.0)), minf(span_m * 1.6, 2.0 * float(plan.get("aim_zoom_m", 9.0)))) / voxel_m
	view.set_focus(_vox(m))
	var cam: Dictionary = view.renderer.free_camera()
	if float(cam.get("zoom", 0.0)) > 0.0:
		view.renderer.free_zoom(want / float(cam["zoom"]))
	var ok := await until(func(): return _near_middle(m), 4.0)
	await frames(4)
	say("aim at %s (%s): camera %s, on screen at %s" % [JSON.stringify(m), "centred" if ok else "NOT centred",
		JSON.stringify(view.renderer.free_camera()), JSON.stringify(_project(m))])


## ORDERS-UI-LIVE-5: capture 4's crown stroke ran down behind the AI log panel. After the aim,
## the stroke's points must sit in open picture, clear of the HUD's panels (`_panel_rects`);
## when one does not, the camera's focus is shifted so the points' box centres on
## OPEN_CENTRE (the open middle, left of the log and under the bar), then zoomed out a step,
## at most three tries. Logs where the points landed.
func _aim_clear(path: Array, mid: Array, span_m: float) -> void:
	await _aim(mid, span_m)
	for attempt in 3:
		var rects := _panel_rects()
		var pts: Array = path.map(func(m): return _project(m))
		var covered := pts.filter(func(q): return q.x < 0.0 or q.y < 0.0 or q.x > 1920.0 or q.y > 1080.0 or _in_rects(q, rects))
		if covered.is_empty():
			say("aim clear: stroke points %s are in open picture" % JSON.stringify(pts.map(func(q): return q.round())))
			return
		var box := Rect2(pts[0], Vector2.ZERO)
		for q in pts:
			box = box.expand(q)
		var d: Vector2 = OPEN_CENTRE - box.get_center()
		# The picture moves by −J·w when the focus moves by w (voxels, on the ground plane).
		var m0 := _project(mid)
		var jx := (_project([mid[0] + 0.5, mid[1], mid[2]]) - m0) / (0.5 / voxel_m)
		var jz := (_project([mid[0], mid[1], mid[2] + 0.5]) - m0) / (0.5 / voxel_m)
		var det := jx.x * jz.y - jx.y * jz.x
		var cam: Dictionary = view.renderer.free_camera()
		if absf(det) < 1e-6 or not (cam.get("focus") is Vector3):
			break
		var wx := -(d.x * jz.y - d.y * jz.x) / det
		var wz := -(jx.x * d.y - jx.y * d.x) / det
		var focus: Vector3 = cam["focus"] + Vector3(wx, 0.0, wz)
		if attempt > 0:
			view.renderer.free_zoom(1.25)
		view.set_focus(focus)
		await until(func(): return Vector3(view.renderer.free_camera().get("focus", Vector3.ZERO)).distance_to(focus) < 0.5, 4.0)
		await frames(6)
		say("aim clear: %d of %d stroke points under a panel or off the picture; focus moved by (%.1f, %.1f) voxels%s" % [
			covered.size(), pts.size(), wx, wz, ", zoomed out" if attempt > 0 else ""])
	var left: Array = path.map(func(m): return _project(m)).filter(func(q): return _in_rects(q, _panel_rects()))
	say("aim clear: %d stroke points still under a panel" % left.size())


## The HUD's panels on screen (the AI log, the colonist bar, the tools column, the dev menu
## and the order card when shown), padded by PANEL_PAD so a crop round the pointer stays clear.
func _panel_rects() -> Array:
	var out := []
	for c in [hud.log_box, hud.log_line, hud.rail, hud.clock, hud.tools, hud.dev_menu, hud.card]:
		if c != null and c.is_visible_in_tree():
			out.append(c.get_global_rect().grow(PANEL_PAD))
	return out


func _in_rects(q: Vector2, rects: Array) -> bool:
	for r in rects:
		if r.has_point(q):
			return true
	return false


## Whether `q` is within reach of a visible mark (its hover would open a tip or a card).
func _on_mark(q: Vector2) -> bool:
	for k in hud._glyphs:
		var l: Label = hud._glyphs[k]
		if l.visible and (hud.get_global_transform() * (l.position + l.size * 0.5)).distance_to(q) < Look.GLYPH_HOVER_PX + 8.0:
			return true
	return false


func _near_middle(m: Array) -> bool:
	var q := _project(m)
	return q.x >= 0.0 and q.distance_to(Vector2(960, 540)) < 200.0


func _middle(path: Array) -> Array:
	var sum := Vector3.ZERO
	for p in path:
		sum += Vector3(p[0], p[1], p[2])
	sum /= maxf(path.size(), 1)
	return [sum.x, sum.y, sum.z]


func _span(path: Array) -> float:
	var s := 0.0
	for a in path:
		for b in path:
			s = maxf(s, Vector3(a[0], a[1], a[2]).distance_to(Vector3(b[0], b[1], b[2])))
	return s


## Animal `id`'s place (metres) from the session's animal rows; [] when it is gone.
func _animal_state(id: int) -> String:
	var rows = session.query("animals", null)
	if rows is Array:
		for a in rows:
			if int(a.get("id", -1)) == id:
				return "%s, den %s" % [a.get("state", "?"), JSON.stringify(a.get("den"))]
	return "gone"


func _animal_m(id: int) -> Array:
	var rows = session.query("animals", null)
	if rows is Array:
		for a in rows:
			if int(a["id"]) == id:
				return [float(a["x_m"]), float(a["y_m"]), float(a["z_m"])]
	return []

func _vox(m: Array) -> Vector3:
	return Vector3(float(m[0]), float(m[1]), float(m[2])) / voxel_m


func _project(m: Array) -> Vector2:
	return view.world_screen(_vox(m))


## The point `f` (0..1) along a path of metres, on screen (a null point is `first`, the press).
func _along(path: Array, f: float, first := Vector2(-1, -1)) -> Vector2:
	var at := func(m) -> Vector2: return first if m == null else _project(m)
	if path.size() == 1:
		return at.call(path[0])
	var x := f * (path.size() - 1)
	var i := mini(int(x), path.size() - 2)
	var a: Vector2 = at.call(path[i])
	var b: Vector2 = at.call(path[i + 1])
	if a.x < 0.0 or b.x < 0.0:
		return Vector2(-1, -1)
	return a.lerp(b, x - i)


func _box_round(c: Vector2, w: int, h: int) -> Array:
	var x0 := clampi(int(c.x - w / 2), 0, 1920 - w)
	var y0 := clampi(int(c.y - h / 2), 0, 1080 - h)
	return [x0, y0, x0 + w, y0 + h]


func _rect_pad(r: Rect2, pad: float) -> Array:
	var g := r.grow(pad)
	return [maxi(0, int(g.position.x)), maxi(0, int(g.position.y)), mini(1920, int(g.end.x)), mini(1080, int(g.end.y))]


func _rect_box(c: Control, pad: float) -> Array:
	return _rect_pad(c.get_global_rect(), pad)


## The colonist bar's crop: its first chips at a readable scale (16:9 from the bar's left end,
## the world under it for context), not the whole 1920-px strip.
func _bar_box() -> Array:
	# HUD-RAIL: the rail replaced the bar; its crop is the rail's top, at the right.
	var r: Rect2 = hud.rail.get_global_rect()
	var w := minf(r.size.x + 48.0, 960.0)
	var x0 := clampi(int(r.position.x - 24.0), 0, 1920 - int(w))
	var y0 := clampi(int(r.position.y - 24.0), 0, 1080 - int(w * 9.0 / 16.0))
	return [x0, y0, x0 + int(w), y0 + int(w * 9.0 / 16.0)]


func _named_box(name: String) -> Array:
	match name:
		"log":
			return _rect_box(hud.log_box, 24)
		"bar":
			return _bar_box()
		"card":
			return _rect_box(hud.card, 60)
	return [0, 0, 1920, 1080]


# --- what happened ---------------------------------------------------------------------------

## Once a frame: the newest colony reply's refusals, interruptions and impossible orders, each
## logged once (tick, colonist, order, reason), and a status line every 10 sim seconds.
func _watch() -> void:
	if session == null or spawn_tick < 0:
		return
	var r: Dictionary = hud.reply if hud != null else {}
	if r.is_empty() or r == last_colony:
		pass
	else:
		last_colony = r
		for d in r.get("designations", []):
			var id := int(d["id"])
			for f in d.get("refused", []):
				_event("refused", {"tick": int(f["since"]), "colonist": int(f["by"]), "order": id, "kind": d["kind"], "reason": f["why"], "dots": d.get("priority"), "at": d.get("at")})
			if d.get("interrupted") is Dictionary:
				var it: Dictionary = d["interrupted"]
				_event("interrupted", {"tick": int(it["since"]), "colonist": int(it["by"]), "order": id, "kind": d["kind"], "reason": it["cause"], "at": d.get("at")})
			if d.get("blocked") != null:
				_event("impossible", {"tick": tick, "colonist": -1, "order": id, "kind": d["kind"], "reason": d["blocked"], "at": d.get("at")})
			var nd = d.get("not_delivered")
			if nd is Dictionary and str(nd.get("reason", "")) != "en_route":
				_event("not_delivered", {"tick": tick, "colonist": -1, "order": id, "kind": d["kind"], "reason": nd.get("reason"), "at": d.get("at")})
			if d.get("by") != null:
				_event("taken", {"tick": tick, "colonist": int(d["by"]), "order": id, "kind": d["kind"], "reason": "", "at": d.get("at")})
	if sim_t() >= _next_report:
		_next_report += 10.0
		var c = session.query("clock", null)
		var parts := []
		for col in r.get("colonists", []):
			parts.append("%d:%s/%s h%.2f r%.2f f%.2f" % [col["id"], col.get("job"), col.get("phase"), float(col.get("hunger", 0)), float(col.get("rest", 0)), float(col.get("fear", 0))])
		say("status %s | orders %d | %s | frames %d" % [c.get("time_of_day", "?") if c is Dictionary else "?", r.get("designations", []).size(), ", ".join(parts), frames_written])


func _event(kind: String, e: Dictionary) -> void:
	var key := "%s/%d/%d/%s" % [kind, e["order"], e["colonist"], e["reason"]]
	if _seen_events.has(key):
		return
	_seen_events[key] = true
	e["event"] = kind
	e["sim_t"] = sim_t()
	if kind == Log.IMPOSSIBLE and not shot_states.has(kind) and _impossible.is_empty() and _impossible_tries < 4:
		_impossible = e
	e["video_s"] = frames_written / float(fps)
	events.append(e)
	say("EVENT %s" % JSON.stringify(e))


# --- pictures --------------------------------------------------------------------------------

## Save the next drawn frame as DIR/<name>.png, with its crop box for the sheet.
func still(name: String, box: Array) -> void:
	if name == "" or boxes.has(name):
		return
	_want_still = name
	_still_box = box
	await RenderingServer.frame_post_draw
	await frames(2)


func _start_video() -> void:
	RenderingServer.frame_post_draw.connect(_post_draw)
	if video_s <= 0.0:
		return
	var path := out.path_join("orders-ui-live.mp4")
	var size := root.get_texture().get_image().get_size()
	var img := root.get_texture().get_image()
	_ff_format = "rgba" if img.get_format() == Image.FORMAT_RGBA8 else "rgb24"
	var args := PackedStringArray(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", _ff_format,
		"-s", "%dx%d" % [size.x, size.y], "-r", str(fps), "-i", "-",
		"-c:v", "libx264", "-preset", "medium", "-crf", "12", "-pix_fmt", "yuv444p", path])
	_ff = OS.execute_with_pipe("ffmpeg", args)
	say("video -> %s (%s %dx%d, %d fps, %.0fx)" % [path, _ff_format, size.x, size.y, fps, rate])


func _stop_video() -> void:
	if _ff.is_empty():
		return
	var io: FileAccess = _ff["stdio"]
	io.close()
	var pid := int(_ff["pid"])
	var end := Time.get_ticks_msec() + 120000
	while OS.is_process_running(pid) and Time.get_ticks_msec() < end:
		OS.delay_msec(100)
	_ff = {}


func _post_draw() -> void:
	if _want_still != "":
		var img := root.get_texture().get_image()
		img.save_png(out.path_join(_want_still + ".png"))
		boxes[_want_still] = _still_box
		print("SHOT %s" % out.path_join(_want_still + ".png"))
		_want_still = ""
	if _ff.is_empty() or _done or spawn_tick < 0:
		return
	var per := rate * TICK_HZ / float(fps)
	var due := int(floor((tick - spawn_tick) / per)) + 1
	if due <= frames_written:
		return
	var img := root.get_texture().get_image()
	if (_ff_format == "rgba") != (img.get_format() == Image.FORMAT_RGBA8):
		img.convert(Image.FORMAT_RGBA8 if _ff_format == "rgba" else Image.FORMAT_RGB8)
	var data := img.get_data()
	var io: FileAccess = _ff["stdio"]
	var total := int(video_s * fps)
	while frames_written < due and frames_written < total:
		io.store_buffer(data)
		frames_written += 1
	if frames_written >= total:
		_done = true


func _write_json(name: String, v) -> void:
	var f := FileAccess.open(out.path_join(name), FileAccess.WRITE)
	f.store_string(JSON.stringify(v, " "))
	f.close()
