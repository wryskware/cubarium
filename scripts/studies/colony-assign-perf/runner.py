#!/usr/bin/env python3
"""COLONY-ASSIGN-PERF (copied from WRAP-APP-3): the colony tick probe on the 512^2 torus and the wide ring, side by side.

Each arm runs `colony_tick_probe` through run-study.py on its own L3 group (slot 0 torus, slot 1
ring), writes probe.jsonl / err.log / rss.log under OUT/<arm>/, and is profiled with perf (if
permitted) twice: a flat profile from the landing line for 90 s (it covers the first ticks after
the landing), and a DWARF call-graph profile for 40 s once 5 ticks in a row each take over
1.5 s (the slow stretch). Reports land beside the data. A summary.json per arm and OUT/DONE end
the job.
"""
import argparse, json, os, shutil, signal, subprocess, sys, threading, time
from pathlib import Path

p = argparse.ArgumentParser()
p.add_argument("--compare", required=True)
p.add_argument("--base-torus", required=True)
p.add_argument("--base-ring", required=True)
p.add_argument("--bin", required=True)
p.add_argument("--study", required=True)
p.add_argument("--out", required=True, type=Path)
p.add_argument("--torus-config", required=True)
p.add_argument("--ring-config", required=True)
p.add_argument("--ticks", default="2500")
p.add_argument("--wall-s", default="7200")
p.add_argument("--threads", default="12")
a = p.parse_args()
a.out.mkdir(parents=True, exist_ok=True)


def perf_ok():
    if not shutil.which("perf"):
        return "perf not installed"
    r = subprocess.run(["perf", "stat", "-e", "cpu-clock", "--", "true"], capture_output=True, text=True, timeout=30)
    return None if r.returncode == 0 else ("perf denied: " + r.stderr[-400:])


PERF = perf_ok()


def perf(pid, out, seconds, graph):
    """Attach perf to `pid` for `seconds`, then write its report; never raises."""
    data = out.with_suffix(".data")
    cmd = ["perf", "record", "-q", "-e", "cpu-clock", "-p", str(pid), "-o", str(data)]
    cmd += ["-F", "49", "--call-graph", "dwarf,4096"] if graph else ["-F", "199"]
    try:
        subprocess.run(cmd + ["--", "sleep", str(seconds)], capture_output=True, text=True, timeout=seconds + 120)
        flat = ["perf", "report", "--stdio", "--no-children", "--sort", "symbol", "--percent-limit", "0.3", "-i", str(data)]
        with open(str(out) + ".flat.txt", "w") as f:
            subprocess.run(flat + (["-g", "none"] if graph else []), stdout=f, stderr=subprocess.STDOUT, timeout=900)
        if graph:
            with open(str(out) + ".callers.txt", "w") as f:
                subprocess.run(["perf", "report", "--stdio", "--children", "--sort", "symbol", "--percent-limit", "3",
                                "-g", "caller,2,callee,function,percent", "--max-stack", "40", "-i", str(data)],
                               stdout=f, stderr=subprocess.STDOUT, timeout=1500)
    except Exception as e:  # noqa: BLE001
        Path(str(out) + ".error.txt").write_text(repr(e))


def arm(name, slot, config, extra):
    d = a.out / name
    d.mkdir(parents=True, exist_ok=True)
    cmd = [sys.executable, a.study, "--slot", str(slot), "--", a.bin, f"config={config}", "seed=7",
           f"ticks={a.ticks}", f"wall_s={a.wall_s}", f"threads={a.threads}", "hold_s=4", *extra]
    (d / "command.json").write_text(json.dumps(cmd) + "\n")
    summary = dict(arm=name, command=cmd, perf=PERF or "ok", slow_ticks=0, max_tick_ms=0, ticks=0, landing_profiled=False,
                   slow_profiled=False)
    t0 = time.monotonic()
    child = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=open(d / "err.log", "w"), text=True, start_new_session=True)
    perfs, run = [], 0
    rss_log = open(d / "rss.log", "w")

    def rss():
        while child.poll() is None:
            try:
                kb = max(int(l.split()[1]) for l in open(f"/proc/{child.pid}/status") if l.startswith("VmRSS"))
                rss_log.write(f"{time.monotonic() - t0:.0f} {kb}\n"); rss_log.flush()
            except Exception:  # noqa: BLE001
                pass
            time.sleep(10)

    threading.Thread(target=rss, daemon=True).start()
    with open(d / "probe.jsonl", "w") as out:
        for line in child.stdout:
            out.write(line); out.flush()
            try:
                row = json.loads(line)
            except ValueError:
                continue
            ev = row.get("event")
            if ev == "landed":
                leader = os.sched_getaffinity(child.pid)
                masks = {t.name: sorted(os.sched_getaffinity(int(t.name)))
                         for t in Path(f"/proc/{child.pid}/task").iterdir()}
                (d / "affinity.json").write_text(json.dumps(masks, indent=1) + "\n")
                if not masks or any(set(m) != leader for m in masks.values()) or len(leader) < int(a.threads):
                    os.killpg(child.pid, signal.SIGTERM)
                    raise RuntimeError("worker affinity differs or pool exceeds its L3 group")
            if ev == "landed" and PERF is None:
                th = threading.Thread(target=perf, args=(child.pid, d / "perf-landing", 90, False)); th.start(); perfs.append(th)
                summary["landing_profiled"] = True
            if ev in ("founded", "landed", "dig_done", "wall_cap", "end"):
                summary[ev] = row
            if "wall_ms" in row:
                summary["ticks"] += 1
                ms = row["wall_ms"]
                summary["max_tick_ms"] = max(summary["max_tick_ms"], ms)
                run = run + 1 if ms > 1500 else 0
                if ms > 1500:
                    summary["slow_ticks"] += 1
                    summary.setdefault("first_slow_i", row["i"])
                if run >= 5 and not summary["slow_profiled"] and PERF is None:
                    summary["slow_profiled"] = True
                    summary["slow_profile_from_i"] = row["i"]
                    th = threading.Thread(target=perf, args=(child.pid, d / "perf-slow", 40, True)); th.start(); perfs.append(th)
    summary["rc"] = child.wait()
    for th in perfs:
        th.join()
    summary["wall_s"] = time.monotonic() - t0
    (d / "summary.json").write_text(json.dumps(summary, indent=1) + "\n")


threads = [threading.Thread(target=arm, args=("torus", 0, a.torus_config, [])),
           threading.Thread(target=arm, args=("ring", 1, a.ring_config, ["ring=1"]))]
for t in threads:
    t.start()
for t in threads:
    t.join()
ok = True
for name, base in [("torus", a.base_torus), ("ring", a.base_ring)]:
    d = a.out / name
    summary = d / "summary.json"
    if not summary.exists() or json.loads(summary.read_text()).get("rc") != 0:
        ok = False
        continue
    check = subprocess.run([sys.executable, a.compare, "--base", base, "--tip", str(d / "probe.jsonl"),
                            "--out", str(d / "compare.json"), "--ticks", a.ticks], timeout=60)
    ok = ok and check.returncode == 0
(a.out / ("SAME_DECISIONS" if ok else "DECISION_MISMATCH")).write_text(time.strftime("%FT%T") + "\n")
if ok:
    (a.out / "DONE").write_text("both worlds complete; 2500 ticks each, jobs/dig identical to 23f077d1\n")
else:
    (a.out / "FAILED").write_text("incomplete run or decisions changed; read */compare.json and */err.log\n")
    raise SystemExit(1)
