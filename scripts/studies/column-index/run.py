#!/usr/bin/env python3
"""COLUMN-INDEX timing batch (one labd job, one host, one L3 group; LAYOUT-SPIKE's runner).

  run.py OUT TREE

TREE/target/release/examples/column_probe is built by the job's prebuild from the column-index
branch. Arms, in order, twice: base (CUBARIUM_COLUMN_INDEX unset: today's searches), index (=1),
settle (=2: the index and the touched-only settle), base_end. Each arm runs every save. Then perf
stat on s1m723 and World 5 for base, index, settle at ticks=T and ticks=0 (the difference is the
ticks alone). Writes OUT/<pass>/<arm>/<save>.jsonl, OUT/table.tsv, OUT/perf.tsv, OUT/host.txt,
OUT/report.txt and the marker OUT/COLUMN-DONE (OUT/COLUMN-FAILED on error). OUT is labd's task
out dir, where the spec's done_marker is looked for.
"""
import json, os, subprocess, sys, time, traceback
from pathlib import Path

OUT = Path(sys.argv[1])
TREE = Path(sys.argv[2])
BIN = TREE / "target/release/examples/column_probe"
LIB = Path("/home/wrysk/wryskware/cubarium/runs/checkpoints/library/terrarium-wide/eco-health-2026-10-25-colony_on-1ed12445")
SAVES = {f"s{k}m723": (LIB / f"s{k}/m000723", 400) for k in (1, 2, 3)}
SAVES["world5"] = (Path("/home/wrysk/wryskware/cubarium/runs/layout-spike-2026-11-02/saves/world5"), 160)
THREADS = "8"
ARMS = [("base", None), ("index", "1"), ("settle", "2"), ("base_end", None)]
PHASES = ["FloraStep", "Prune", "SkyCache", "Drown", "Light", "Drink", "Feed", "Grow", "Cover",
          "Decompose", "SeedBank", "Propagate", "Crowns", "Settle", "FaunaStep"]


def env_for(mode):
    env = dict(os.environ)
    env.pop("CUBARIUM_COLUMN_INDEX", None)
    if mode is not None:
        env["CUBARIUM_COLUMN_INDEX"] = mode
    return env


def probe(save, ticks, mode, log):
    cmd = [str(BIN), str(save), str(ticks), THREADS, "2"]
    t = time.time()
    with open(log, "w") as f:
        subprocess.run(cmd, stdout=f, stderr=subprocess.STDOUT, env=env_for(mode), check=True, timeout=1800)
    return time.time() - t


def read(log):
    start = digest = summary = None
    for line in open(log):
        if not line.startswith("{"):
            continue
        j = json.loads(line)
        if j["kind"] == "start":
            start = j
        elif j["kind"] == "digest":
            digest = j
        elif j["kind"] == "summary":
            summary = j
    return start, digest, summary


def host_facts():
    lines = [f"host {os.uname().nodename}"]
    allowed = [l for l in open("/proc/self/status") if l.startswith("Cpus_allowed_list")]
    lines += [l.strip() for l in allowed]
    try:
        cpu = int(allowed[0].split()[-1].split(",")[0].split("-")[0])
        base = Path(f"/sys/devices/system/cpu/cpu{cpu}/cache")
        for idx in sorted(base.glob("index*")):
            lvl, typ = (idx / "level").read_text().strip(), (idx / "type").read_text().strip()
            lines.append(f"cpu{cpu} L{lvl} {typ} {(idx / 'size').read_text().strip()} shared {(idx / 'shared_cpu_list').read_text().strip()}")
    except Exception as e:  # facts only
        lines.append(f"cache facts: {e}")
    try:
        lines.append("loadavg " + open("/proc/loadavg").read().strip())
    except Exception:
        pass
    return "\n".join(lines) + "\n"


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "host.txt").write_text(host_facts())
    rows = []
    for p in (1, 2):
        for arm, mode in ARMS:
            d = OUT / f"pass{p}" / arm
            d.mkdir(parents=True, exist_ok=True)
            for name, (save, ticks) in SAVES.items():
                log = d / f"{name}.jsonl"
                secs = probe(save, ticks, mode, log)
                start, digest, s = read(log)
                row = {"pass": p, "arm": arm, "save": name, "secs": round(secs, 1),
                       "stands": start["stands"], "ground": start["ground"], "animals": start["animals"],
                       "stand_bytes": start["stand_bytes"], "ground_bytes": start["ground_bytes"],
                       "stand_columns": start["stand_columns"], "ground_columns": start["ground_columns"],
                       "load_s": start["load_s"], "plant_ticks": s["plant_ticks"],
                       "plant_wall_ms": s["plant_wall_ms"], "other_wall_ms": s["other_wall_ms"]}
                for ph in PHASES:
                    row[f"p_{ph}"] = s["plant"].get(ph, 0.0)
                row["o_FaunaStep"] = s["other"].get("FaunaStep", 0.0)
                row["o_Settle"] = s["other"].get("Settle", 0.0)
                row["digest_plants"], row["digest_animals"] = digest["plants"], digest["animals"]
                rows.append(row)
                print(json.dumps(row), flush=True)
    keys = list(rows[0].keys())
    with open(OUT / "table.tsv", "w") as f:
        f.write("\t".join(keys) + "\n")
        for r in rows:
            f.write("\t".join(str(r[k]) for k in keys) + "\n")
    # perf: the ticks alone, as (ticks=T) - (ticks=0).
    events = "cache-references,cache-misses,L1-dcache-loads,L1-dcache-load-misses,instructions,cycles"
    prow = []
    for name in ("s1m723", "world5"):
        save, ticks = SAVES[name]
        for arm, mode in ARMS[:3]:
            got = {}
            for t in (ticks, 0):
                out = OUT / "perf" / f"{name}-{arm}-t{t}.csv"
                out.parent.mkdir(parents=True, exist_ok=True)
                cmd = ["perf", "stat", "-x", ",", "-o", str(out), "-e", events, "--",
                       str(BIN), str(save), str(t), THREADS, "2"]
                r = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.STDOUT, env=env_for(mode), timeout=1800)
                vals = {}
                if r.returncode == 0 and out.exists():
                    for line in out.read_text().splitlines():
                        parts = line.split(",")
                        if len(parts) > 2 and parts[0].replace(".", "").isdigit():
                            vals[parts[2].split(":")[0]] = float(parts[0])
                got[t] = vals
            diff = {e: got[ticks].get(e, float("nan")) - got[0].get(e, float("nan")) for e in events.split(",")}
            prow.append((f"{name}:{arm}", diff))
    with open(OUT / "perf.tsv", "w") as f:
        f.write("arm\t" + "\t".join(events.split(",")) + "\tmiss_rate\tL1_miss_rate\n")
        for arm, d in prow:
            mr = d["cache-misses"] / d["cache-references"] if d["cache-references"] else float("nan")
            l1 = d["L1-dcache-load-misses"] / d["L1-dcache-loads"] if d["L1-dcache-loads"] else float("nan")
            f.write(arm + "\t" + "\t".join(f"{d[e]:.0f}" for e in events.split(",")) + f"\t{mr:.4f}\t{l1:.4f}\n")
    subprocess.run([sys.executable, str(Path(__file__).with_name("read.py")), str(OUT)], check=False)
    (OUT / "COLUMN-DONE").write_text("done\n")


if __name__ == "__main__":
    try:
        main()
    except Exception:
        OUT.mkdir(parents=True, exist_ok=True)
        (OUT / "COLUMN-FAILED").write_text(traceback.format_exc())
        raise
