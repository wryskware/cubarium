"""Run the hosted World 5 fixture on the lab's 5090, including a forced overflow lap."""
import json
import math
import os
import subprocess
import sys
from pathlib import Path

out = Path(sys.argv[2])
out.mkdir(parents=True, exist_ok=True)
if sys.argv[1] == "build":
    subprocess.run(["cargo", "build", "-p", "cubarium", "--release", "--features", "rtx", "--example", "hosted_vram"], check=True)
    sys.exit(0)
if sys.argv[1] == "ready":
    assert Path("target/release/examples/hosted_vram").is_file()
    sys.exit(0)

for mode in ("cull", "overflow"):
    env = dict(os.environ, CUBARIUM_PLANT_TIMES="1", MESA_VK_DEVICE_SELECT="10de:2b85!")
    if mode == "overflow":
        env["CUBARIUM_PLANT_BENCH_OVERFLOW"] = "1"
    log = out / (mode + ".log")
    memory = out / (mode + "-memory.json")
    with log.open("w") as stream:
        subprocess.run(["scripts/run-study.py", "--slot", "0", "--", "target/release/examples/hosted_vram",
                        "--save", "/home/wrysk/wryskware/cubarium/runs/saves/world5-67153",
                        "--width", "3840", "--height", "2160", "--fine", "--settle", "20", "--run", "30",
                        "--out", str(memory)], env=env, stdout=stream, stderr=subprocess.STDOUT, check=True)
    measured = json.loads(memory.read_text())
    if "5090" not in measured["device"]:
        raise RuntimeError(measured["device"])
    stages = {}
    for line in log.read_text().splitlines():
        if line.startswith("PLANT_GPU "):
            _, stage, ms, count = line.split()
            stages.setdefault(stage, []).append(float(ms))
    result = {"device": measured["device"], "peak_reserved_mib": measured["peak_reserved_mib"],
              "peak_live_mib": measured["peak"]["live_mib"], "stages": {}}
    for stage in ("expand", "bytes", "cull"):
        times = sorted(stages[stage])
        result["stages"][stage] = {"count": len(times), "median_ms": times[len(times)//2],
                                   "p95_ms": times[math.ceil(.95*len(times))-1], "max_ms": times[-1]}
    (out / (mode + "-timings.json")).write_text(json.dumps(result, indent=2) + "\n")
