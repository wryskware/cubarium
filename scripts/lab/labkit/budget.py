"""EC2 budget: the dollars Wrysk granted, what instances spent and what running approvals
may still spend. An approval whose --max-usd exceeds what is left is refused before anything
launches. The budget only ever blocks launches: it never stops or alters a running instance.

Tables (store.SCHEMA; CREATE IF NOT EXISTS, so an old database gains them in place on open):
  ec2_grants  one row per authorization: when, USD and his words (a note is required)
  ec2_spend   one row per terminated instance: hours and estimated USD at its type's price

  ec2_egress  one row per measured EC2 -> home transfer (rsync --stats bytes received; S3 is
              in-region and free) or per billed amount entered with `lab budget transfer GB`

Spent = ec2_spend rows + the running instance's cost so far + transfer. Transfer is priced per
UTC calendar month: GB out beyond `[ec2] egress_free_gb_month` (AWS's 100 GB/month free tier)
at `[ec2] egress_usd_gb` (0.09); GB = 1e9 bytes, a little above AWS's 2^30 count. On first open of a database that
predates the table, `migrate` copies every past `host-down` (host ec2, with est_usd) from the
event log once, keyed by event seq, so a second run adds nothing. Prices are the configured
spot prices: estimates; the AWS bill is the truth.
"""

import datetime
import json
import math

from .store import read_events

BACKFILLED = "budget:backfilled"
LIVE = ("launching", "up", "down-failed")  # an instance exists and costs money
EGRESS_USD_GB = 0.09        # [ec2] egress_usd_gb default: us-east-1 internet egress, first 10 TB
EGRESS_FREE_GB_MONTH = 100  # [ec2] egress_free_gb_month default: AWS's free tier
GB = 1e9
EPS = 1e-9


class BudgetError(ValueError):
    """An approval over the remaining budget; more budget needs Wrysk's word."""


def past_downs(events_path):
    """ec2 `host-down` events that carry a cost estimate, in log order."""
    records, _ = read_events(events_path)
    return [r for r in records if r.get("event") == "host-down" and r.get("host") == "ec2"
            and r.get("est_usd") is not None]


def migrate(store, events_path):
    """Count the event log's past ec2 spend once (idempotent: keyed by seq, then marked)."""
    if store.kv_get(BACKFILLED):
        return 0
    added = 0
    for record in past_downs(events_path):
        before = store.one("SELECT 1 FROM ec2_spend WHERE key=?", f"event:{record['seq']}")
        store.x("INSERT OR IGNORE INTO ec2_spend(key, instance, approval, ended, hours, usd, reason) "
                "VALUES(?, ?, ?, ?, ?, ?, ?)", f"event:{record['seq']}", record.get("instance"),
                record.get("approval"), record.get("t"), record.get("hours"), float(record["est_usd"]),
                record.get("reason"))
        added += before is None
    store.kv_set(BACKFILLED, dict(rows=added))
    return added


def record_spend(store, instance, approval, ended, hours, usd, reason):
    key = f"{instance or 'unknown'}@{ended:.3f}"
    store.x("INSERT OR IGNORE INTO ec2_spend(key, instance, approval, ended, hours, usd, reason) "
            "VALUES(?, ?, ?, ?, ?, ?, ?)", key, instance, approval, ended, hours, usd, reason)


def record_transfer(store, at, instance, nbytes, what):
    store.x("INSERT INTO ec2_egress(at, instance, bytes, what) VALUES(?, ?, ?, ?)", float(at), instance,
            float(nbytes), what)


def check_transfer(gb, note):
    if not (isinstance(gb, (int, float)) and math.isfinite(gb) and gb > 0):
        raise ValueError("a transfer entry needs a positive GB amount")
    if not (note or "").strip():
        raise ValueError("a transfer entry needs --note naming its source (e.g. the AWS bill)")


def egress_config(cfg):
    cfg = cfg or {}
    return dict(usd_gb=float(cfg.get("egress_usd_gb", EGRESS_USD_GB)),
                free_gb=float(cfg.get("egress_free_gb_month", EGRESS_FREE_GB_MONTH)))


def month_of(at):
    return datetime.datetime.fromtimestamp(at, datetime.timezone.utc).strftime("%Y-%m")


def transfer_cost(rows, egress):
    """Per UTC month: GB out, GB billed past the free allowance, USD. rows: dicts with at, bytes."""
    months = {}
    for row in rows:
        month = month_of(row["at"])
        months[month] = months.get(month, 0.0) + float(row["bytes"]) / GB
    out = []
    for month in sorted(months):
        billed = max(0.0, months[month] - egress["free_gb"])
        out.append(dict(month=month, gb=months[month], billed_gb=billed, usd=billed * egress["usd_gb"]))
    return dict(months=out, gb=sum(m["gb"] for m in out), usd=sum(m["usd"] for m in out))


def transfer_rows(store):
    if not _has(store, "ec2_egress"):
        return []
    return [dict(r) for r in store.q("SELECT at, instance, bytes, what FROM ec2_egress ORDER BY at, id")]


def transfer_now(store, cfg, now):
    """This month's GB out and the price of the next GB (0 while inside the free allowance)."""
    egress = egress_config(cfg)
    month = month_of(now)
    gb = sum(float(r["bytes"]) for r in transfer_rows(store) if month_of(r["at"]) == month) / GB
    return dict(month=month, month_gb=gb, free_gb=egress["free_gb"],
                usd_gb_now=egress["usd_gb"] if gb >= egress["free_gb"] else 0.0)


def check_grant(usd, note):
    if not (isinstance(usd, (int, float)) and math.isfinite(usd) and usd > 0):
        raise ValueError("a budget grant needs a positive USD amount")
    if not (note or "").strip():
        raise ValueError("a budget grant needs --note with Wrysk's words authorizing it")


def grant(store, usd, note, at):
    check_grant(usd, note)
    store.x("INSERT INTO ec2_grants(at, usd, note) VALUES(?, ?, ?)", float(at), float(usd), note.strip())


def parse_at(text, now):
    """--at accepts an ISO date or date-time (local time); default now."""
    if not text:
        return now
    return datetime.datetime.fromisoformat(text).timestamp()


def _has(store, table):
    return store.one("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?", table) is not None


def summary(store, ec2_state, price_of, now, events_path=None, egress=None):
    """Granted, spent (finished + running so far + transfer), committed and remaining, in USD.

    price_of(type) -> spot USD/h or None. egress: the [ec2] table (egress_usd_gb,
    egress_free_gb_month). A read-only store that predates the tables reads past spend from
    the event log instead (what `migrate` will copy on the daemon's start).
    """
    egress = egress_config(egress)
    rows = transfer_rows(store)
    transfer = transfer_cost(rows, egress)
    transfer.update(egress)
    if _has(store, "ec2_grants"):
        grants = [dict(r) for r in store.q("SELECT at, usd, note FROM ec2_grants ORDER BY at, id")]
    else:
        grants = []
    if _has(store, "ec2_spend") and store.kv_get(BACKFILLED):
        finished = [dict(r) for r in store.q("SELECT * FROM ec2_spend ORDER BY ended")]
    else:  # not migrated yet: the same rows migrate() would write
        finished = [dict(instance=r.get("instance"), approval=r.get("approval"), ended=r.get("t"),
                         hours=r.get("hours"), usd=float(r["est_usd"]), reason=r.get("reason"))
                    for r in (past_downs(events_path) if events_path else [])]
    s = ec2_state or {}
    running = None
    committed = 0.0
    if s.get("state") in LIVE and s.get("launched") is not None:
        price = s.get("price_usd_h")
        if price is None:
            price = price_of(s.get("type"))
        hours = max(0.0, (now - s["launched"]) / 3600)
        usd = hours * float(price or 0)
        # This instance's share of transfer: what the month's bill would be without its bytes.
        mine = [r for r in rows if s.get("instance") and r.get("instance") == s.get("instance")]
        others = [r for r in rows if not (s.get("instance") and r.get("instance") == s.get("instance"))]
        transfer_usd = transfer["usd"] - transfer_cost(others, egress)["usd"]
        running = dict(approval=s.get("approval"), type=s.get("type"), hours=hours, usd=usd,
                       price_known=price is not None, max_usd=s.get("max_usd"), transfer_usd=transfer_usd,
                       transfer_gb=sum(float(r["bytes"]) for r in mine) / GB)
        committed = max(0.0, float(s.get("max_usd") or 0) - usd - transfer_usd)
    elif s.get("state") == "approved":  # granted, launch in progress: the whole cap is held
        committed = float(s.get("max_usd") or 0)
    granted = sum(g["usd"] for g in grants)
    spent_done = sum(f["usd"] for f in finished)
    spent = spent_done + (running["usd"] if running else 0.0) + transfer["usd"]
    return dict(granted=granted, spent=spent, spent_finished=spent_done, finished=finished,
                running=running, committed=committed, remaining=granted - spent - committed,
                grants=grants, transfer=transfer)


def check(budget, max_usd):
    """Refuse an approval over the remaining budget (raises BudgetError)."""
    if max_usd > budget["remaining"] + EPS:
        raise BudgetError(
            f"EC2 budget: ${max(0.0, budget['remaining']):.2f} left of ${budget['granted']:.2f} granted "
            f"(spent ${budget['spent']:.2f}, committed ${budget['committed']:.2f}); --max-usd {max_usd:g} "
            f"exceeds it. More budget needs Wrysk's word, recorded with "
            f"`lab budget grant USD --note \"<his words>\"`.")


def status_line(budget):
    return f"ec2 budget: ${budget['remaining']:.2f} left of ${budget['granted']:.2f}"


def report(budget):
    """The `lab budget` text."""
    lines = ["EC2 budget (estimates at configured spot prices; the AWS bill is the truth)"]
    finished = budget["finished"]
    running = budget["running"]
    spent_note = f"{len(finished)} finished ${budget['spent_finished']:.2f}"
    if running:
        price = "" if running["price_known"] else ", price unknown"
        spent_note += f" + running {running['type']} {running['hours']:.2f} h ${running['usd']:.2f}{price}"
    if budget.get("transfer") and budget["transfer"]["usd"]:
        spent_note += f" + transfer ${budget['transfer']['usd']:.2f}"
    lines.append(f"  granted    ${budget['granted']:8.2f}")
    lines.append(f"  spent      ${budget['spent']:8.2f}   ({spent_note})")
    transfer = budget.get("transfer")
    if transfer:
        months = ", ".join(f"{m['month']} {m['gb']:.1f} GB" + (f" ({m['billed_gb']:.1f} billed)" if m["billed_gb"] else "")
                           for m in transfer["months"]) or "none recorded"
        lines.append(f"  transfer   ${transfer['usd']:8.2f}   (EC2 -> home: {months}; "
                     f"{transfer['free_gb']:g} GB/month free, then ${transfer['usd_gb']:g}/GB)")
    commit_note = ""
    if running:
        commit_note = (f"   (approval {running['approval']}: max ${float(running['max_usd'] or 0):.2f} "
                       f"less ${running['usd']:.2f} spent"
                       + (f" and ${running['transfer_usd']:.2f} transfer" if running.get("transfer_usd") else "") + ")")
    lines.append(f"  committed  ${budget['committed']:8.2f}{commit_note}")
    lines.append(f"  remaining  ${budget['remaining']:8.2f}")
    lines.append("grants:")
    if not budget["grants"]:
        lines.append("  none: approvals are refused until Wrysk grants a budget")
    for g in budget["grants"]:
        when = datetime.datetime.fromtimestamp(g["at"]).strftime("%Y-%m-%d %H:%M")
        lines.append(f"  {when}  ${g['usd']:.2f}  {json.dumps(g['note'], ensure_ascii=False)}")
    if finished:
        lines.append("finished instances:")
        for f in finished:
            when = datetime.datetime.fromtimestamp(f["ended"]).strftime("%Y-%m-%d %H:%M") if f.get("ended") else "?"
            hours = f"{f['hours']:.2f} h" if f.get("hours") is not None else "? h"
            lines.append(f"  {when}  {f.get('instance') or '?'}  {hours}  ${f['usd']:.2f}  {f.get('reason') or ''}")
    return "\n".join(lines)
