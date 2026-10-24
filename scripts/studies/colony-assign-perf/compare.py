#!/usr/bin/env python3
"""Fail on any changed tick's jobs/dig; summarize assignment and landing timings."""
import argparse
import json
import statistics
from pathlib import Path


def read(path, expected):
    events, ticks = {}, []
    for line in path.read_text().splitlines():
        row = json.loads(line)
        if "event" in row:
            events[row["event"]] = row
        else:
            for field in ("i", "tick", "jobs", "dig", "colony", "wall_ms"):
                assert field in row, (path, field)
            ticks.append(row)
    assert "end" in events and "wall_cap" not in events, (path, events.keys())
    assert len(ticks) == expected, (path, len(ticks), expected)
    assert [r["i"] for r in ticks] == list(range(expected)), path
    return events, ticks


def timings(rows):
    def median(xs):
        return statistics.median(xs) if xs else None
    groups = {False: [], True: []}
    for r in rows[10:]:
        blocked = any(d["blocked"] == "no_store_room" for d in r["dig"])
        groups[blocked].append(r)
    return dict(first_10_max_ms=max(r["wall_ms"] for r in rows[:10]),
                assign_ms={str(k): median([r["colony"]["assign"] for r in v]) for k, v in groups.items()},
                tick_ms={str(k): median([r["wall_ms"] for r in v]) for k, v in groups.items()})


def compare(base, tip, expected):
    be, br = read(base, expected)
    te, tr = read(tip, expected)
    for field in ("size", "topology", "tick", "threads", "water_every", "zc", "corner_y"):
        assert be["founded"][field] == te["founded"][field], ("founding", field)
    assert be["landed"]["colonists"] == te["landed"]["colonists"], "colonist IDs"
    for b, t in zip(br, tr):
        for field in ("i", "tick", "jobs", "dig"):
            assert b[field] == t[field], dict(i=b["i"], tick=b["tick"], field=field, base=b[field], tip=t[field])
    return dict(passed=True, ticks=expected, fields=["jobs", "dig"], base=timings(br), tip=timings(tr))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--base", type=Path, required=True)
    p.add_argument("--tip", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--ticks", type=int, default=2500)
    a = p.parse_args()
    try:
        result = compare(a.base, a.tip, a.ticks)
    except Exception as e:
        result = dict(passed=False, error=str(e))
    a.out.write_text(json.dumps(result, indent=2) + "\n")
    print(("PASS" if result["passed"] else "FAIL") + " same decisions: " + str(a.tip))
    raise SystemExit(0 if result["passed"] else 1)
