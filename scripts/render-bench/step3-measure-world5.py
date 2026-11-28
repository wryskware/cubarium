#!/usr/bin/env python3
"""STEP3-MEASURE: the real app's four World 5 windows at 4K on the RTX 5090, for the app before
render step 3 (main 5204b0cf7) and after it (main e8c59e2d0), with the same driver, test script,
save, size, config and settings; then the headless hosted VRAM fixture for both. STEP3_BASE and
STEP3_TIP name other revisions (APP-STALL-2: `app-stall-2-world5.json`).

    python3 scripts/render-bench/step3-measure-world5.py build|ready|run OUT [--short]

build: each revision from `git archive` into OUT/<arm>/src (never a checkout of this worktree),
  the same measurement hooks applied to both (HOOKS: opt-in RENDER_METER events, printed only
  under CUBARIUM_FRAME_LOG, which only the bench sets), this tree's tests/render_meter.gd copied
  in, then the release extension (driver.py prepare --root, into that tree's own game/bin) and
  the hosted_vram example, each tree with its own target.
run: per arm, the app (driver.py run --root: OUT/<arm>/app/summary.json), then hosted_vram at the
  same size and config (OUT/<arm>/vram.json); then OUT/paired.json, the two arms side by side,
  and OUT/DONE. `--short` (the proof) runs every window for RENDER_BENCH_WINDOW_SCALE of its
  length at a small size.

A counter the base does not print is absent (null), never zero (driver.py `counters_absent`).
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
# APP-STALL-2: STEP3_BASE and STEP3_TIP name the two revisions (the step 3 pair by default).
ARMS = {"base": os.environ.get("STEP3_BASE", "5204b0cf7"), "tip": os.environ.get("STEP3_TIP", "e8c59e2d0")}
SAVE = Path("/home/wrysk/wryskware/cubarium/runs/saves/world5-67153")
# The app's presentation config (game/world/world_view.gd DEFAULT_CONFIG); hosted_vram's own
# default is terrarium-wide, so it is named.
CONFIG = "config/desktop/terrarium.toml"
PATHS = ["Cargo.toml", "Cargo.lock", "crates", "vendor", "game", "config", "assets", "scripts", "art/buildings"]
GPU = {"MESA_VK_DEVICE_SELECT": "10de:2b85!", "CUBARIUM_GPU": "5090"}

# (file, anchor, replacement): each anchor must occur exactly once in both revisions.
WALL = "std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64()"
HOOKS = [
    # A finished free (camera) frame: its GPU core+resolve ms and its latency.
    ("crates/cubarium/src/sink/gpu/hosted.rs",
     "        for (meta, buf, times, latency, handoff) in done {\n"
     "            if let Ok(mut s) = self.stats.lock() {\n"
     "                s.free_frames += 1;\n",
     "        for (meta, buf, times, latency, handoff) in done {\n"
     "            if let Ok(mut s) = self.stats.lock() {\n"
     "                s.free_frames += 1;\n"
     "                meter_event(\"free_frame\", times.as_ref().map_or(-1.0, |t| t.core() + t.resolve), latency);\n"),
    # The allocator's live and reserved bytes at each of the app's own VRAM samples.
    ("crates/cubarium/src/sink/gpu/hosted.rs",
     "                    if let Some(r) = &report {\n                        vram_labels(r);\n",
     "                    if let Some(r) = &report {\n                        vram_labels(r);\n"
     "                        if meter_on() {\n"
     "                            eprintln!(\"RENDER_METER {}\", serde_json::json!({\"event\":\"vram\",\"wall_s\":" + WALL + ",\n"
     "                                \"live_mib\":r.total_allocated_bytes as f64 / 1048576.0,\"reserved_mib\":r.total_reserved_bytes as f64 / 1048576.0}));\n"
     "                        }\n"),
    # One sim tick's own time (the step alone, as step_ms has it).
    ("crates/cubarium-session/src/session.rs",
     "            let ns = at.elapsed().as_nanos() as u64;\n"
     "            self.shared.stages[LoopStage::Step as usize].fetch_add(ns, Ordering::Relaxed);\n",
     "            let ns = at.elapsed().as_nanos() as u64;\n"
     "            self.shared.stages[LoopStage::Step as usize].fetch_add(ns, Ordering::Relaxed);\n"
     "            if std::env::var_os(\"CUBARIUM_FRAME_LOG\").is_some() {\n"
     "                eprintln!(\"RENDER_METER {{\\\"event\\\":\\\"tick\\\",\\\"wall_s\\\":{},\\\"ms\\\":{},\\\"tick\\\":{}}}\",\n"
     "                    " + WALL + ", ns as f64 / 1e6, r.sim.world().tick());\n"
     "            }\n"),
]


def hook(tree):
    for name, old, new in HOOKS:
        path = tree / name
        source = path.read_text()
        # APP-STALL-2: a revision that already prints the hook's lines (app-stall prints
        # `free_frame` itself) is left as it is, so no event prints twice.
        added = new[len(old):] if new.startswith(old) else new
        if all(line.strip() in source for line in added.splitlines() if line.strip()):
            continue
        if source.count(old) != 1:
            raise RuntimeError(f"measurement hook anchor occurs {source.count(old)} times in {path}")
        path.write_text(source.replace(old, new))


def primary():
    common = subprocess.check_output(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], cwd=ROOT, text=True)
    return Path(common.strip()).parent


def extract(revision, tree):
    tree.mkdir(parents=True)
    archive = tree.parent / "source.tar"
    subprocess.run(["git", "archive", "-o", archive, revision, *PATHS], cwd=ROOT, check=True)
    subprocess.run(["tar", "-xf", archive, "-C", tree], check=True)
    archive.unlink()
    hook(tree)
    # The same test script in both arms (it is unchanged since the base; copied to be sure).
    shutil.copy2(ROOT / "game/tests/render_meter.gd", tree / "game/tests/render_meter.gd")
    target = tree / "target"
    target.mkdir()
    (target / ".wrysk-tree").write_text(str(tree) + "\n")


def build(out):
    for arm, revision in ARMS.items():
        tree = out / arm / "src"
        if tree.exists():
            shutil.rmtree(tree)
        extract(revision, tree)
        env = dict(os.environ, RENDER_BENCH_COMMIT="", RENDER_BENCH_SAVE=str(SAVE))
        subprocess.run([sys.executable, ROOT / "scripts/render-bench/driver.py", "prepare", "--root", tree,
                        "--out", out / arm / "app"], env=env, check=True)
        with (out / arm / "vram-build.log").open("w") as log:
            subprocess.run(["cargo", "build", "--release", "-p", "cubarium", "--features", "rtx", "--example", "hosted_vram"],
                           cwd=tree, env=dict(env, CARGO_TARGET_DIR=str(tree / "target")), stdout=log, stderr=subprocess.STDOUT, check=True)
    (out / "revisions.json").write_text(json.dumps(ARMS) + "\n")


def ready(out):
    for arm in ARMS:
        tree = out / arm / "src"
        for f in (tree / "game/bin/libcubarium_godot.so", tree / "target/release/examples/hosted_vram"):
            if not f.is_file():
                raise RuntimeError(f"missing {f}")
    if not SAVE.is_dir():
        raise RuntimeError(f"missing save {SAVE}")


def vram(arm, out, size, short):
    tree = out / arm / "src"
    report = out / arm / "vram.json"
    settle, run = ("5", "5") if short else ("20", "30")
    command = [ROOT / "scripts/run-study.py", "--slot", "0", "--", tree / "target/release/examples/hosted_vram",
               "--save", SAVE, "--config", CONFIG, "--width", size[0], "--height", size[1], "--fine",
               "--settle", settle, "--run", run, "--out", report]
    with (out / arm / "vram.log").open("w") as log:
        subprocess.run(["timeout", "--kill-after=10", "400", *map(str, command)], cwd=tree,
                       env=dict(os.environ, **GPU), stdout=log, stderr=subprocess.STDOUT, check=True)
    measured = json.loads(report.read_text())
    if "5090" not in measured["device"]:
        raise RuntimeError(f"hosted_vram ran on {measured['device']}")
    return measured


def labels(phase):
    return {l["label"]: l["mib"] for l in phase.get("labels", [])}


def pair(out, apps, vrams):
    """The two arms side by side: every scalar of every window, null where a revision lacks it."""
    base, tip = apps["base"], apps["tip"]
    windows = []
    for b, t in zip(base["windows"], tip["windows"], strict=True):
        keys = [k for k in dict.fromkeys(list(b) + list(t)) if not isinstance(b.get(k, t.get(k)), (dict, list))]
        row = {"name": b["name"], "metrics": {k: {"base": b.get(k), "tip": t.get(k)} for k in keys if k != "name"}}
        row["gpu_pass_ms"] = {k: {"base": b["gpu_pass_ms"].get(k), "tip": t["gpu_pass_ms"].get(k)}
                              for k in dict.fromkeys(list(b.get("gpu_pass_ms") or {}) + list(t.get("gpu_pass_ms") or {}))}
        row["budget"] = {"base": b["budget"]["statement"], "tip": t["budget"]["statement"]}
        row["plant_meter"] = {"base": b.get("plant_meter"), "tip": t.get("plant_meter")}
        windows.append(row)
    # Memory: the tool's phases for both, and the tip-minus-base live difference at the
    # settled view, accounted by label; the residual is what the labels shown do not cover.
    memory = {"app": {"base": base.get("memory"), "tip": tip.get("memory")}, "tool": {}}
    for arm, m in vrams.items():
        memory["tool"][arm] = {"peak_live_mib": m["peak"]["live_mib"], "peak_phase": m["peak"]["phase"],
                               "peak_reserved_mib": m["peak_reserved_mib"],
                               "phases": [{k: p.get(k) for k in ("phase", "live_mib", "reserved_mib", "largest_live_mib")} for p in m["phases"]]}
    settled = {arm: next(p for p in m["phases"] if p["phase"].startswith("settled")) for arm, m in vrams.items()}
    lb, lt = labels(settled["base"]), labels(settled["tip"])
    moved = sorted(((k, lt.get(k, 0.0) - lb.get(k, 0.0)) for k in set(lb) | set(lt)), key=lambda kv: -abs(kv[1]))
    total = settled["tip"]["live_mib"] - settled["base"]["live_mib"]
    shown = moved[:25]
    memory["tool"]["settled_live_difference_mib"] = {
        "tip_minus_base": total, "by_label": dict(shown),
        "residual_outside_these_labels": total - sum(v for _, v in shown),
        "note": "labels are the allocator's top-N per phase (hosted_vram --top); a label outside either list reads 0"}
    result = {"revisions": ARMS, "size": base["size"], "counters_absent": {"base": base["counters_absent"], "tip": tip["counters_absent"]},
              "windows": windows, "memory": memory}
    (out / "paired.json").write_text(json.dumps(result, indent=2) + "\n")


def run(out, short):
    size = os.environ.get("RENDER_BENCH_SIZE", "640x360" if short else "3840x2160")
    env = dict(os.environ, **GPU, RENDER_BENCH_SIZE=size, RENDER_BENCH_SAVE=str(SAVE), RENDER_BENCH_COMMIT="",
               RENDER_BENCH_ARGS="--print-world-fps", CUBARIUM_PLANT_TIMES="1")
    if short:
        env.setdefault("RENDER_BENCH_WINDOW_SCALE", "0.1")
    apps, vrams = {}, {}
    for arm in ARMS:
        app = out / arm / "app"
        subprocess.run([sys.executable, ROOT / "scripts/render-bench/driver.py", "run", "--root", out / arm / "src",
                        "--out", app], env=env, check=True)
        apps[arm] = json.loads((app / "summary.json").read_text())
    for arm in ARMS:
        vrams[arm] = vram(arm, out, size.split("x"), short)
    pair(out, apps, vrams)
    (out / "DONE").write_text("PASS\n")


def main():
    phase, out = sys.argv[1], Path(sys.argv[2]).resolve()
    short = "--short" in sys.argv[3:]
    out.mkdir(parents=True, exist_ok=True)
    try:
        if phase == "build":
            build(out)
        elif phase == "ready":
            ready(out)
        elif phase == "run":
            run(out, short)
        else:
            raise ValueError(phase)
    except Exception as error:
        (out / "FAILED").write_text(f"{phase}: {error}\n")
        raise


if __name__ == "__main__":
    main()
