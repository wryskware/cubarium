#!/usr/bin/env python3
"""HANDOFF-LAND: fail loudly when a perf_ab run that asked for the GPU frame handoff did not get it.

    handoff_gate.py RUNDIR [--gpu ARM ...] [--verify ARM] [--fault ARM] [--cpu ARM ...]

Each ARM is RUNDIR/ARM/perf.json (and perf.log beside it) from game/tests/perf_ab.gd.
  --gpu     asked for the GPU path: every phase has handoff frames / frames taken >= 0.9.
  --verify  as --gpu, and the verify mode compared frames: same > 0, differ == 0.
  --fault   CUBARIUM_FRAME_HANDOFF_FAULT ran: the fault was injected, the handoff engaged before
            it and is off at the end, and the last phase still takes frames, none through it.
  --cpu     asked for the CPU path: no handoff frames.
Prints one PASS/FAIL line per check; exits 1 with "FAILED: reasons" if any check fails.
"""
import json
import sys
from pathlib import Path

MIN_SHARE = 0.9
fails = []


def check(ok, what):
    print(("PASS " if ok else "FAIL ") + what)
    if not ok:
        fails.append(what)


def load(run, arm):
    p = Path(run) / arm / "perf.json"
    try:
        d = json.loads(p.read_text())
    except (OSError, ValueError) as e:
        check(False, f"{arm}: no perf.json ({e})")
        return None
    phases = d.get("phases") or []
    check(bool(phases), f"{arm}: {len(phases)} phase(s) measured")
    return d if phases else None


def gpu_share(arm, d):
    for r in d["phases"]:
        taken = r.get("godot_frames_taken", 0)
        frames = r.get("handoff", {}).get("frames", 0)
        share = frames / taken if taken else 0.0
        check(taken > 0 and share >= MIN_SHARE,
              f"{arm} {r.get('phase')}: handoff frames / frames taken {frames}/{taken} = {share:.2f} (want >= {MIN_SHARE})"
              f" state {r.get('handoff', {}).get('state')!r}")


def main(argv):
    if len(argv) < 2:
        print(__doc__)
        return 2
    run = argv[1]
    groups = {"--gpu": [], "--verify": [], "--fault": [], "--cpu": []}
    cur = None
    for a in argv[2:]:
        if a in groups:
            cur = a
        elif cur is None:
            print(f"handoff_gate: {a!r} before any of {list(groups)}")
            return 2
        else:
            groups[cur].append(a)
    for arm in groups["--gpu"] + groups["--verify"]:
        d = load(run, arm)
        if d is None:
            continue
        info = d.get("info", {})
        check(info.get("frame_path") in ("gpu", "verify"), f"{arm}: frame path {info.get('frame_path')!r}")
        gpu_share(arm, d)
        if arm in groups["--verify"]:
            same = sum(r.get("handoff", {}).get("same", 0) for r in d["phases"])
            differ = sum(r.get("handoff", {}).get("differ", 0) for r in d["phases"])
            check(same > 0, f"{arm}: verify compared {same} frame(s) the same (want > 0)")
            check(differ == 0, f"{arm}: verify found {differ} frame(s) that differ (want 0)")
    for arm in groups["--fault"]:
        d = load(run, arm)
        if d is None:
            continue
        end = d.get("info", {}).get("handoff_end", {})
        log = (Path(run) / arm / "perf.log").read_text(errors="replace") if (Path(run) / arm / "perf.log").exists() else ""
        check("fault injected" in log, f"{arm}: the fault was injected (perf.log)")
        check(end.get("frames", 0) > 0, f"{arm}: {end.get('frames', 0)} frame(s) came through the handoff before the fault")
        check(str(end.get("state", "")).startswith("off"), f"{arm}: off at the end ({end.get('state')!r})")
        last = d["phases"][-1]
        check(last.get("godot_frames_taken", 0) > 0 and last.get("handoff", {}).get("frames", 0) == 0,
              f"{arm} {last.get('phase')}: {last.get('godot_frames_taken', 0)} frame(s) taken, "
              f"{last.get('handoff', {}).get('frames', 0)} through the handoff (want > 0 and 0)")
    for arm in groups["--cpu"]:
        d = load(run, arm)
        if d is None:
            continue
        frames = sum(r.get("handoff", {}).get("frames", 0) for r in d["phases"])
        check(d.get("info", {}).get("frame_path") == "cpu" and frames == 0,
              f"{arm}: frame path {d.get('info', {}).get('frame_path')!r}, {frames} handoff frame(s) (want cpu, 0)")
    if fails:
        more = f" (+{len(fails) - 3} more above)" if len(fails) > 3 else ""
        print(f"FAILED: {len(fails)} check(s): " + "; ".join(fails[:3]) + more)
        return 1
    print("handoff gate: all checks pass")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
