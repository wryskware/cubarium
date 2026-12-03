"""Run the traced-sun World 5 fixture on the lab's 5090, including a forced overflow lap."""
import json
import math
import os
import subprocess
import sys
from pathlib import Path

root = Path(__file__).resolve().parents[2]
primary = Path(subprocess.check_output(
    ["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], cwd=root, text=True).strip()).parent
binary = root / "target/release/examples/hosted_vram"
out = Path(sys.argv[2]).resolve()
out.mkdir(parents=True, exist_ok=True)
if sys.argv[1] == "build":
    (out / "source-commit").write_text(subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True))
    subprocess.run(["cargo", "build", "-p", "cubarium", "--release", "--features", "rtx", "--example", "hosted_vram"], cwd=root, check=True)
    sys.exit(0)
if sys.argv[1] == "ready":
    assert binary.is_file()
    sys.exit(0)

# The primary checkout holds the ignored fine and building models. Keep the
# executable and authored inputs on this branch and the job's writes in its output.
fixture = out / "fixture"
fixture.mkdir(exist_ok=True)
for name, source in (("art", primary / "art"), ("assets", root / "assets"), ("config", root / "config")):
    link = fixture / name
    if not link.exists():
        link.symlink_to(source, target_is_directory=True)

for mode in ("cull", "overflow"):
    env = dict(os.environ, CUBARIUM_PLANT_TIMES="1", MESA_VK_DEVICE_SELECT="10de:2b85!")
    if mode == "overflow":
        env["CUBARIUM_PLANT_BENCH_OVERFLOW"] = "1"
    log = out / (mode + ".log")
    memory = out / (mode + "-memory.json")
    with log.open("w") as stream:
        subprocess.run([str(root / "scripts/run-study.py"), "--slot", "0", "--", str(binary),
                        "--save", "/home/wrysk/wryskware/cubarium/runs/saves/world5-67153",
                        "--width", "3840", "--height", "2160", "--fine", "--four-samples", "--shadow", "traced",
                        "--settle", "20", "--run", "30",
                        "--out", str(memory)], cwd=fixture, env=env, stdout=stream, stderr=subprocess.STDOUT, check=True)
    measured = json.loads(memory.read_text())
    if "5090" not in measured["device"]:
        raise RuntimeError(measured["device"])
    phase = "install"
    frames = {}
    samples = []
    storage = {}
    for line in log.read_text().splitlines():
        if line.startswith("hosted_vram:") and "settle frames" in line:
            phase = "downpour"
        elif line.startswith("hosted_vram:") and "frames running" in line:
            phase = "finished"
        elif line.startswith("PLANT_FRAME "):
            _, frame, interval = line.split()
            frames[int(frame)] = {"phase": phase, "interval_ms": float(interval), "gpu_ms": {}}
        elif line.startswith("PLANT_STORAGE "):
            _, frame, upload, resident = line.split()
            prior, _ = storage.get(int(frame), (0, 0))
            storage[int(frame)] = (int(upload) + prior, int(resident))
        elif line.startswith("PLANT_GPU "):
            _, stage, ms, items, frame = line.split()
            samples.append((int(frame), stage, float(ms), int(items)))

    def distribution(values):
        ordered = sorted(values)
        if not ordered:
            return {"count": 0}
        return {"count": len(ordered), "median_ms": ordered[len(ordered) // 2],
                "p95_ms": ordered[math.ceil(.95 * len(ordered)) - 1], "max_ms": ordered[-1]}

    for frame, stage, ms, _ in samples:
        if frame in frames:
            stamps = frames[frame]["gpu_ms"]
            stamps[stage] = stamps.get(stage, 0.0) + ms
    result = {"device": measured["device"], "peak_reserved_mib": measured["peak_reserved_mib"],
              "peak_live_mib": measured["peak"]["live_mib"], "peak_labels": measured["peak"]["labels"]}
    for phase in ("install", "downpour"):
        phase_frames = [f for f in frames.values() if f["phase"] == phase]
        metrics = {"feed_frame_interval": distribution([f["interval_ms"] for f in phase_frames][1:])}
        for stage in ("expand", "fork", "bytes", "cull"):
            metrics[stage] = distribution([f["gpu_ms"][stage] for f in phase_frames if stage in f["gpu_ms"]])
        metrics["expand_including_fork"] = distribution([
            f["gpu_ms"].get("expand", 0) + f["gpu_ms"].get("fork", 0) for f in phase_frames
            if "expand" in f["gpu_ms"] or "fork" in f["gpu_ms"]])
        storage_samples = [storage[i] for i, f in frames.items() if f["phase"] == phase and i in storage]
        metrics["expand_upload_bytes"] = sum(upload for upload, _ in storage_samples)
        metrics["peak_resident_geometry_and_bins_bytes"] = max((n for _, n in storage_samples), default=0)
        result[phase] = metrics
    for stage in ("expand", "bytes", "cull"):
        if not result["downpour"][stage]["count"]:
            raise RuntimeError(f"No downpour {stage} samples in {log}")
    (out / (mode + "-timings.json")).write_text(json.dumps(result, indent=2) + "\n")
