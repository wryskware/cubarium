#!/usr/bin/env python3
"""FOUNDING-FAST-B (a): founding wall time, direct against simulate, at 512² and 1024² seed 1 on
terrarium-wide.toml, as FOUNDING-PROFILE measured it (tick_profile --founding-only, 12 threads,
one L3 group per instance, CUBARIUM_FOUNDING_PROFILE trace). Slot 0 runs 512 direct, 512 simulate,
1024 direct in turn; slot 1 runs 1024 simulate beside them. Writes {out}/<size>-<mode>/ and
{out}/summary.md, then DONE. No perf (the timer trace is enough)."""
import argparse
import json
from pathlib import Path
import sys
import threading

sys.path.insert(0, str(Path(__file__).parent))
import common  # noqa: E402

p = argparse.ArgumentParser()
p.add_argument("--bin", required=True)
p.add_argument("--config", required=True)
p.add_argument("--study", required=True)
p.add_argument("--out", required=True)
a = p.parse_args()
out = Path(a.out)
cfg = {m: common.variant(a.config, m, out / "cfg") for m in ("direct", "simulate")}
results = {}


def arm(slot, size, mode):
    d = out / f"{size}-{mode}"
    cmd = ["python3", a.study, "--slot", str(slot), "--", a.bin, "--config", str(cfg[mode]),
           "--size", f"{size}x128x{size}", "--seeds", "1", "--threads", "12", "--founding-only"]
    r = common.run(cmd, d, env={"CUBARIUM_FOUNDING_PROFILE": "1"}, wall_s=3 * 3600)
    founding, trace = None, []
    for line in (d / "stdout.log").read_text().splitlines():
        try:
            row = json.loads(line)
        except ValueError:
            continue
        if row.get("kind") == "founding":
            founding = row
    for line in (d / "stderr.log").read_text().splitlines():
        if line.startswith("founding_profile "):
            trace.append(json.loads(line.removeprefix("founding_profile ")))
    r.update(founding=founding, trace=trace)
    (d / "result.json").write_text(json.dumps(r, indent=2) + "\n")
    results[(size, mode)] = r


def lane(slot, arms):
    for size, mode in arms:
        arm(slot, size, mode)


lanes = [threading.Thread(target=lane, args=(0, [(512, "direct"), (512, "simulate"), (1024, "direct")])),
         threading.Thread(target=lane, args=(1, [(1024, "simulate")]))]
for t in lanes:
    t.start()
for t in lanes:
    t.join()


def stage(r, token):
    rows = [x for x in r["trace"] if x["path"].split(".")[-1] == token]
    return sum(x["inclusive_s"] for x in rows if not any(x["path"].startswith(y["path"] + ".") for y in rows))


lines = ["# FOUNDING-FAST-B founding time (seed 1, terrarium-wide.toml, eidolon 12 threads per instance)", "",
         "FOUNDING-PROFILE on main (simulate, with 9 Hz perf): 512² 222.053 s, 1024² 2001.004 s.", "",
         "|size|mode|rc|founding_s|wall_s|peak RSS GiB|pre_roll s|water_gate s|settling s|placement s|world_new s|",
         "|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|"]
for (size, mode), r in sorted(results.items()):
    f = (r.get("founding") or {}).get("founding_s")
    lines.append(f"|{size}|{mode}|{r['rc']}|{f if f is None else round(f, 3)}|{r['wall_s']:.1f}|{r['peak_rss_kib']/1024**2:.2f}|"
                 + "|".join(f"{stage(r, t):.3f}" for t in ("pre_roll", "water_gate", "settling", "placement", "world_new")) + "|")
(out / "summary.md").write_text("\n".join(lines) + "\n")
(out / "DONE").write_text("profile arms finished; read summary.md and <size>-<mode>/result.json\n")
