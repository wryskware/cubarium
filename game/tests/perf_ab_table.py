#!/usr/bin/env python3
"""APP-PERF-AB: one table from the arms' perf_ab.gd and warm_timing.gd logs.

    python3 game/tests/perf_ab_table.py RUN_DIR [ARM ...]   # arms default: every RUN_DIR/*/perf.json

Each arm folder holds perf.json (perf_ab.gd --out) and launch_cold.log / launch_warm.log
(warm_timing.gd --found under CUBARIUM_RENDER_TIMING=1). Prints Markdown: per phase and arm
the CPU frame ms (mean / p95 / p99), fps, renderer fps, GPU ms per frame and each pass's GPU
ms per sample; then the launch lines (pipeline warm-up, first preview, founding).
"""
import json
import re
import sys
from pathlib import Path


def load(arm_dir):
    p = arm_dir / "perf.json"
    try:
        return json.loads(p.read_text())
    except (OSError, ValueError):
        return None


LAUNCH = [
    ("warm-up Still", re.compile(r"warm-up Still compiled in (\d+) ms")),
    ("warm-up All", re.compile(r"warm-up All compiled in (\d+) ms \((\d+) ms since start\)")),
    ("waited for warm-up", re.compile(r"waited (\d+) ms for the warm-up")),
    ("hub up", re.compile(r"WARM hub up at (\d+) ms")),
    ("first preview after ask", re.compile(r"WARM first preview picture at -?\d+ ms \((-?\d+) ms after asking\)")),
    ("founded", re.compile(r"WARM live: founded in (\d+) ms")),
    ("first live frame after ask", re.compile(r"first live frame -?\d+ ms after that \((-?\d+) ms after asking\)")),
    ("launch wall s", re.compile(r"wall_s=([\d.]+)")),
]


def launch(path):
    try:
        text = path.read_text(errors="replace")
    except OSError:
        return {}
    out = {}
    for name, rx in LAUNCH:
        found = rx.findall(text)
        if found:
            v = found[0] if not isinstance(found[0], tuple) else found[0][0]
            if name == "waited for warm-up":
                v = str(sum(int(x) for x in found))
            out[name] = v
    return out


def main():
    run = Path(sys.argv[1])
    arms = sys.argv[2:] or sorted(p.parent.name for p in run.glob("*/perf.json"))
    data = {a: load(run / a) for a in arms}
    phases = []
    for a in arms:
        for row in (data[a] or {}).get("phases", []):
            if row["phase"] not in phases:
                phases.append(row["phase"])
    print(f"# APP-PERF {run}\n")
    for a in arms:
        info = (data[a] or {}).get("info", {})
        print(f"- **{a}**: {json.dumps(info)}")
    for ph in phases:
        rows = {a: next((r for r in (data[a] or {}).get("phases", []) if r["phase"] == ph), None) for a in arms}
        print(f"\n## {ph}\n")
        print("| metric | " + " | ".join(arms) + " |")
        print("|---|" + "---|" * len(arms))

        def line(name, get):
            cells = []
            for a in arms:
                r = rows[a]
                try:
                    v = get(r) if r else None
                except (KeyError, TypeError):
                    v = None
                cells.append("" if v is None else f"{v:.2f}")
            print(f"| {name} | " + " | ".join(cells) + " |")

        line("CPU frame ms mean", lambda r: r["frame_ms"]["mean"])
        line("CPU frame ms p95", lambda r: r["frame_ms"]["p95"])
        line("CPU frame ms p99", lambda r: r["frame_ms"]["p99"])
        line("frames over 20 ms", lambda r: r["frame_ms"]["over_20"])
        line("Godot process ms", lambda r: r["process_ms"])
        line("Godot fps", lambda r: r["fps"])
        line("renderer fps", lambda r: r["renderer_fps"])
        line("raster width", lambda r: r["raster"][0])
        line("raster height", lambda r: r["raster"][1])
        line("free camera zoom (voxels)", lambda r: r.get("free_zoom"))
        line("free camera drawn zoom (voxels)", lambda r: r.get("free_drawn_zoom"))
        line("frames Godot took / s", lambda r: r["godot_frames_taken"] / r["wall_s"])
        line("take (bytes into Godot) ms / frame taken", lambda r: r.get("take_ms_per_frame"))
        line("bridge (Image + texture update) ms / frame taken", lambda r: r["bridge_ms_per_frame"])
        line("GPU handoff frames / frame taken", lambda r: r.get("handoff", {}).get("frames", 0) / max(r["godot_frames_taken"], 1))
        line("verify: frames the same", lambda r: r.get("handoff", {}).get("same", 0))
        line("verify: frames that differ", lambda r: r.get("handoff", {}).get("differ", 0))
        line("take + upload ms / frame taken", lambda r: r.get("bridge_total_ms_per_frame"))
        line("world view _process ms / Godot frame", lambda r: r["godot"]["view_process_ms"])
        line("Godot viewport render GPU ms", lambda r: r["godot"]["render_gpu_ms"])
        line("Godot viewport render CPU ms", lambda r: r["godot"]["render_cpu_ms"])
        line("Godot frame setup CPU ms", lambda r: r["godot"]["setup_cpu_ms"])
        for k in ["gpu_ms", "record_ms", "copy_ms", "free_gpu_ms", "free_wall_ms", "free_latency_ms"]:
            line(f"{k} / frame", lambda r, k=k: r["per_frame"].get(k))
        names = []
        for a in arms:
            for k in ((rows[a] or {}).get("passes") or {}):
                if k not in names:
                    names.append(k)
        for k in sorted(names):
            line(f"GPU {k} ms", lambda r, k=k: r["passes"].get(k))
        line("CoreTimes.water_raster ms", lambda r: r.get("core_water_raster_ms"))
        line("CoreTimes.water_extra ms", lambda r: r.get("core_water_extra_ms"))
        line("CoreTimes.water_listed px", lambda r: r.get("free_water_listed"))
        line("CoreTimes.water_tiles", lambda r: r.get("free_water_tiles"))
        line("fixed walk steps / px mean", lambda r: r.get("walk_steps_mean"))
        line("fixed walk steps / px p99", lambda r: r.get("walk_steps_p99"))
        line("fixed walk unskipped steps / px mean", lambda r: r.get("walk_unskipped_steps_mean"))
        line("fixed walk unskipped steps / px p99", lambda r: r.get("walk_unskipped_steps_p99"))
        line("fixed walk empty prefix / px mean", lambda r: r.get("walk_empty_prefix_mean"))
        line("packs", lambda r: r["packs"])
        line("pack ms / pack", lambda r: r["pack_ms_per_pack"])
    print("\n## Launch (cold: empty caches; warm: the same caches again)\n")
    cols = [f"{a} {k}" for a in arms for k in ("cold", "warm")]
    print("| line | " + " | ".join(cols) + " |")
    print("|---|" + "---|" * len(cols))
    got = {f"{a} {k}": launch(run / a / f"launch_{k}.log") for a in arms for k in ("cold", "warm")}
    for name, _ in LAUNCH:
        print(f"| {name} | " + " | ".join(got[c].get(name, "") for c in cols) + " |")


if __name__ == "__main__":
    main()
