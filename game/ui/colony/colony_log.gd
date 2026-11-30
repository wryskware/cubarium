extends RefCounted
## **What the AI says, derived from the colony** (ORDERS-UI-SHELL): the log's entries from
## the difference between two successive `query("colony")` replies, and each order's and
## colonist's mark state. Pure functions over the replies (no session, no nodes), so the
## tests run them on the fixtures. Wording is colony_words.gd's; this only names keys.
##
## An entry: `key` (a colony_words.gd LINES key), `reason` (the sim's name, or ""), `kind`,
## `designation` (−1 none), `colonist` (−1 none), `count`, `place` (metres, or null),
## `eta_s`.

## The four cases Wrysk keeps distinct, as mark states and log keys.
const NOT_DELIVERED := "not_delivered"
const IMPOSSIBLE := "impossible"
const INTERRUPTED := "interrupted"
const REFUSED := "refused"
const STUCK := "stuck"
const FOUR := [NOT_DELIVERED, IMPOSSIBLE, INTERRUPTED, REFUSED]
const WAITING_REASONS := ["no_colonist_free", "all_resting", "claimed_by_another", "route_not_ready", "waiting_to_commit", "occupied"]


static func _order_impossible(blocked) -> bool:
	# Unknown future reasons stay impossible conservatively.
	return blocked != null and not (blocked in WAITING_REASONS)


## An order's mark state: one of FOUR, else "open" or "claimed". When several hold, the
## first in FOUR's order wins (an order not yet delivered can be nothing else; an impossible
## one is stuck whoever holds it).
static func order_state(d: Dictionary) -> String:
	if d.get("not_delivered") is Dictionary:
		return NOT_DELIVERED
	if _order_impossible(d.get("blocked")):
		return IMPOSSIBLE
	if d.get("interrupted") is Dictionary:
		return INTERRUPTED
	var refused = d.get("refused", [])
	if refused is Array and not refused.is_empty() and d.get("by") == null:
		return REFUSED
	return "claimed" if d.get("by") != null else "open"


## The entry an order's mark shows on hover (its state's line).
static func mark_entry(d: Dictionary) -> Dictionary:
	var state := order_state(d)
	var e := _entry(state, d)
	match state:
		NOT_DELIVERED:
			var nd: Dictionary = d["not_delivered"]
			e["reason"] = str(nd.get("reason", ""))
			if e["reason"] == "en_route":
				e["key"] = "en_route"
				e["eta_s"] = float(nd.get("eta_s", 0.0) if nd.get("eta_s") != null else 0.0)
		IMPOSSIBLE:
			e["reason"] = str(d["blocked"])
		INTERRUPTED:
			e["reason"] = str(d["interrupted"].get("cause", ""))
			e["colonist"] = int(d["interrupted"].get("by", -1))
		REFUSED:
			var r: Dictionary = _newest(d["refused"])
			e["reason"] = str(r.get("why", ""))
			e["colonist"] = int(r.get("by", -1))
		"claimed":
			e["colonist"] = int(d["by"])
	if state in ["open", "claimed"] and d.get("blocked") in WAITING_REASONS:
		e["key"] = "waiting"
		e["reason"] = str(d["blocked"])
	return e


## A colonist's own mark state: "stuck" (its job is blocked), "interrupted", "refused"
## (it declined an order), or "" for none.
static func colonist_state(c: Dictionary) -> String:
	if c.get("blocked") != null:
		return STUCK
	if c.get("interrupted") is Dictionary:
		return INTERRUPTED
	var refused = c.get("refused", [])
	if refused is Array and not refused.is_empty():
		return REFUSED
	return ""


## The entry a colonist's mark shows on hover; `orders` maps designation id to its row.
static func colonist_entry(c: Dictionary, orders: Dictionary) -> Dictionary:
	var state := colonist_state(c)
	var e := {"key": state, "reason": "", "kind": "", "designation": -1, "colonist": int(c.get("id", -1)),
		"count": 0, "place": c.get("at"), "eta_s": 0.0}
	match state:
		STUCK:
			e["key"] = "colonist_impossible"
			e["reason"] = str(c["blocked"])
			e["kind"] = str(c.get("job", ""))
		INTERRUPTED:
			e["reason"] = str(c["interrupted"].get("cause", ""))
			e["designation"] = int(c["interrupted"].get("designation", -1))
		REFUSED:
			var r: Dictionary = _newest(c["refused"])
			e["reason"] = str(r.get("why", ""))
			e["designation"] = int(r.get("designation", -1))
	if e["designation"] >= 0 and orders.has(e["designation"]):
		e["kind"] = str(orders[e["designation"]].get("kind", ""))
	return e


## The log entries between replies `prev` and `curr`, oldest first. `cancelled` holds the ids
## of orders this HUD cancelled (so a vanished one reads as called off, not done). The first
## reply (`prev` empty) is the baseline and says nothing.
static func diff(prev: Dictionary, curr: Dictionary, cancelled := {}) -> Array:
	var out := []
	if prev.is_empty():
		return out
	var before := _by_id(prev.get("designations", []))
	var now := _by_id(curr.get("designations", []))
	var where := _colonist_places(curr)
	var ids := now.keys()
	ids.sort()
	for id in ids:
		var d: Dictionary = now[id]
		var p: Dictionary = before.get(id, {})
		if p.is_empty():
			var nd = d.get("not_delivered")
			if not (nd is Dictionary) or str(nd.get("reason", "")) == "en_route":
				out.append(_entry("made" if nd is Dictionary else "made_instant", d))
		_changes(p, d, out)
	var gone := before.keys()
	gone.sort()
	for id in gone:
		if now.has(id):
			continue
		var p: Dictionary = before[id]
		if cancelled.has(id):
			out.append(_entry("cancelled", p))
		elif str(p.get("status", "")) != "done":
			out.append(_entry("done", p))
	_stations(prev, curr, out)
	_piles(prev, curr, out)
	_reliefs(prev, curr, out)
	for e in out:
		if e["colonist"] >= 0 and where.has(e["colonist"]) and e["key"] in ["taken", INTERRUPTED, REFUSED]:
			e["colonist_at"] = where[e["colonist"]]
	return out


## The keys that speak of an edit's marks (made, delivered, not delivered), which one edit
## says once however many orders it made (ORDERS-UI-LIVE-5).
const EDIT_KEYS := ["made", "made_instant", "delivered", NOT_DELIVERED]


## **One line per edit** (ORDERS-UI-LIVE-5): `entries` (from `diff(prev, curr)`) with the
## mark lines of orders one edit made folded into one line per edit, key and reason, as a
## gather stroke's single order says "Marked 22 for gathering". `edit_of` maps an order id to
## its edit (the first of the edit reply's `ids`); `said` (kept by the caller across replies)
## holds what was said for each edit. The folded line's `count` is the sum of its orders'
## targets, its `designation` and `place` the first's. An edit's "delivered" line waits until
## none of its orders still in `curr` is en route, so it is said once, when its marks are all
## down. Orders of no known edit, and every other key, pass through as they are.
static func group(entries: Array, edit_of: Dictionary, curr: Dictionary, said: Dictionary) -> Array:
	var out := []
	var folded := {}
	for e in entries:
		var id := int(e.get("designation", -1))
		if not (e.get("key", "") in EDIT_KEYS) or not edit_of.has(id):
			out.append(e)
			continue
		var group_key := [int(edit_of[id]), str(e["key"]), str(e.get("reason", ""))]
		if folded.has(group_key):
			if e["key"] != "delivered":
				folded[group_key]["count"] = int(folded[group_key]["count"]) + int(e.get("count", 0))
			continue
		if said.has(group_key):
			continue
		if e["key"] == "delivered" and _edit_en_route(int(edit_of[id]), edit_of, curr):
			continue
		var line: Dictionary = e.duplicate()
		if e["key"] == "delivered":
			line["count"] = _edit_cells(int(edit_of[id]), edit_of, curr)
		folded[group_key] = line
		said[group_key] = true
		out.append(line)
	return out


## Whether an order of edit `edit` in `curr` still has its drone en route.
static func _edit_en_route(edit: int, edit_of: Dictionary, curr: Dictionary) -> bool:
	for d in curr.get("designations", []):
		if d is Dictionary and edit_of.get(int(d.get("id", -1)), -1) == edit:
			var nd = d.get("not_delivered")
			if nd is Dictionary and str(nd.get("reason", "")) == "en_route":
				return true
	return false


## The targets of edit `edit`'s orders in `curr`.
static func _edit_cells(edit: int, edit_of: Dictionary, curr: Dictionary) -> int:
	var n := 0
	for d in curr.get("designations", []):
		if d is Dictionary and edit_of.get(int(d.get("id", -1)), -1) == edit:
			n += int(d.get("cells", 0))
	return n


static func _changes(p: Dictionary, d: Dictionary, out: Array) -> void:
	var nd = d.get("not_delivered")
	var pnd = p.get("not_delivered")
	if pnd is Dictionary and str(pnd.get("reason", "")) == "en_route" and not (nd is Dictionary):
		out.append(_entry("delivered", d))
	if nd is Dictionary and str(nd.get("reason", "")) != "en_route" \
			and not (pnd is Dictionary and pnd.get("reason") == nd.get("reason")):
		var e := _entry(NOT_DELIVERED, d)
		e["reason"] = str(nd.get("reason", ""))
		out.append(e)
	if d.get("by") != null and d.get("by") != p.get("by"):
		var e := _entry("taken", d)
		e["colonist"] = int(d["by"])
		out.append(e)
	if _order_impossible(d.get("blocked")) and d.get("blocked") != p.get("blocked"):
		var e := _entry(IMPOSSIBLE, d)
		e["reason"] = str(d["blocked"])
		out.append(e)
	var i = d.get("interrupted")
	var pi = p.get("interrupted")
	if i is Dictionary and not (pi is Dictionary and _same(pi, i, ["by", "cause", "since"])):
		var e := _entry(INTERRUPTED, d)
		e["reason"] = str(i.get("cause", ""))
		e["colonist"] = int(i.get("by", -1))
		out.append(e)
	var had := {}
	for r in p.get("refused", []):
		had[[int(r.get("by", -1)), str(r.get("why", ""))]] = true
	for r in d.get("refused", []):
		if not had.has([int(r.get("by", -1)), str(r.get("why", ""))]):
			var e := _entry(REFUSED, d)
			e["reason"] = str(r.get("why", ""))
			e["colonist"] = int(r.get("by", -1))
			out.append(e)
	if str(d.get("status", "")) == "done" and str(p.get("status", "")) != "done":
		out.append(_entry("done", d))


## STATIONS-A: each station's post lines between replies: who left it and why (a closing says
## itself), its opening, who took it and why, its closing. Station order, posts in order.
static func _stations(prev: Dictionary, curr: Dictionary, out: Array) -> void:
	var before := _by_id(prev.get("stations", []))
	var now := _by_id(curr.get("stations", []))
	var ids := now.keys()
	ids.sort()
	for id in ids:
		var s: Dictionary = now[id]
		var p: Dictionary = before.get(id, {})
		var was_open := bool(p.get("open", false))
		var is_open := bool(s.get("open", false))
		var posts: Array = s.get("posts", []) if s.get("posts") is Array else []
		var had: Array = p.get("posts", []) if p.get("posts") is Array else []
		var pairs := []
		for i in posts.size():
			var o = had[i] if i < had.size() else {}
			pairs.append([posts[i] if posts[i] is Dictionary else {}, o if o is Dictionary else {}])
		for q in pairs:
			var h = q[0].get("holder")
			var ph = q[1].get("holder")
			if ph != null and h != ph and q[0].get("left_by") == ph and str(q[0].get("left_why", "")) != "closed":
				out.append(_station_entry("post_left", s, int(ph), str(q[0].get("left_why", ""))))
		if is_open and not was_open:
			out.append(_station_entry("post_open", s, -1, ""))
		for q in pairs:
			var h = q[0].get("holder")
			if h != null and h != q[1].get("holder"):
				out.append(_station_entry("post_taken", s, int(h), str(q[0].get("taken_why", ""))))
		if was_open and not is_open:
			out.append(_station_entry("post_closed", s, -1, ""))
		for q in pairs:
			_party(s, q[0], q[1], out)


## HUNT-PARTY: a post's party lines between replies: a muster called, each colonist that joined
## it, and how it ended (set off, gave up, broke up).
static func _party(s: Dictionary, post: Dictionary, had: Dictionary, out: Array) -> void:
	var m = post.get("muster")
	var pm = had.get("muster")
	var was: Array = []
	if m is Dictionary:
		var same: bool = pm is Dictionary and int(pm.get("id", -1)) == int(m.get("id", -2))
		if same:
			was = pm.get("members", [])
		else:
			var e := _station_entry("party_mustering", s, int(m.get("leader", -1)), "")
			e["count"] = int(m.get("seats", 0))
			out.append(e)
		for c in m.get("members", []):
			if int(c) != int(m.get("leader", -1)) and not was.has(c):
				out.append(_station_entry("party_joined", s, int(c), ""))
	var p = post.get("party")
	var pp = had.get("party")
	if p is Dictionary and not (pp is Dictionary and int(pp.get("id", -1)) == int(p.get("id", -2))):
		var members: Array = p.get("members", [])
		var e := _station_entry("party_" + str(p.get("end", "")), s, int(members[0]) if members.size() > 0 else -1, "")
		e["count"] = int(p.get("seats", 0))
		out.append(e)


## DIRT-PILE: a pile set out since the last reply, and a pile that filled up. Pile order.
static func _piles(prev: Dictionary, curr: Dictionary, out: Array) -> void:
	var before := _by_id(prev.get("piles", []))
	var now := _by_id(curr.get("piles", []))
	var ids := now.keys()
	ids.sort()
	for id in ids:
		var p: Dictionary = now[id]
		var e := {"key": "", "reason": "", "kind": "dirt_pile", "designation": -1, "colonist": -1,
			"count": int(p.get("piled", 0)), "place": p.get("at"), "eta_s": 0.0}
		var was: Dictionary = before.get(id, {})
		if was.is_empty():
			e["key"] = "pile_made"
			out.append(e)
		var full := int(p.get("piled", 0)) >= int(p.get("capacity", 0))
		var was_full := not was.is_empty() and int(was.get("piled", 0)) >= int(was.get("capacity", 0))
		if full and not was_full:
			var f := e.duplicate()
			f["key"] = "pile_full"
			out.append(f)


## LATRINE: each colonist in both replies that went since `prev` (its `relieved` newer), in id
## order: where it went (`relieved_latrine`, `relieved_away`, `relieved_here`,
## `relieved_accident`). A colonist new in `curr` is its own baseline and says nothing.
static func _reliefs(prev: Dictionary, curr: Dictionary, out: Array) -> void:
	var before := _by_id(prev.get("colonists", []))
	var now := _by_id(curr.get("colonists", []))
	var ids := now.keys()
	ids.sort()
	for id in ids:
		var r = now[id].get("relieved")
		if not (r is Dictionary) or not before.has(id):
			continue
		var p = before[id].get("relieved")
		if p is Dictionary and int(p.get("tick", -1)) == int(r.get("tick", -2)):
			continue
		out.append({"key": "relieved_" + str(r.get("how", "")), "reason": "", "kind": "", "designation": -1,
			"colonist": int(id), "count": 0, "place": now[id].get("at"), "eta_s": 0.0})


static func _station_entry(key: String, s: Dictionary, colonist: int, reason: String) -> Dictionary:
	return {"key": key, "reason": reason, "kind": str(s.get("kind", "")), "designation": -1,
		"colonist": colonist, "count": 0, "place": s.get("at"), "eta_s": 0.0}


static func _entry(key: String, d: Dictionary) -> Dictionary:
	return {"key": key, "reason": "", "kind": str(d.get("kind", "")), "designation": int(d.get("id", -1)),
		"colonist": -1, "count": int(d.get("cells", 0)), "place": d.get("at"), "eta_s": 0.0}


static func _by_id(rows) -> Dictionary:
	var out := {}
	if rows is Array:
		for r in rows:
			if r is Dictionary:
				out[int(r.get("id", -1))] = r
	return out


static func _colonist_places(reply: Dictionary) -> Dictionary:
	var out := {}
	for c in reply.get("colonists", []):
		if c is Dictionary:
			out[int(c.get("id", -1))] = c.get("at")
	return out


static func _same(a: Dictionary, b: Dictionary, keys: Array) -> bool:
	for k in keys:
		if a.get(k) != b.get(k):
			return false
	return true


static func _newest(rows: Array) -> Dictionary:
	var best := {}
	for r in rows:
		if r is Dictionary and (best.is_empty() or float(r.get("last", 0)) > float(best.get("last", 0))):
			best = r
	return best
