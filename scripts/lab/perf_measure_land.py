#!/usr/bin/env python3
"""One labd prebuild/GPU job for the perf-measure merge; never run interactively.

main's specimens build in an isolated snaprun slot; the tip builds in the worktree's own
target. Only logs and comparison results survive success.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess


BASELINE = "35e66dc65d229f6e8ef829b4c6d2a8ba19a8ea32"


def command(argv, cwd, log, env=None, seconds=270):
    with log.open("w") as stream:
        # timeout signals the process group, including Godot underneath xvfb-run.
        result = subprocess.run(["timeout", "--kill-after=10", str(seconds), *map(str, argv)],
                                cwd=cwd, env=env, stdout=stream, stderr=subprocess.STDOUT,
                                timeout=seconds + 20)
    return result.returncode


def prepare(root, scratch, tip):
    scratch.mkdir(parents=True, exist_ok=True)
    missing = subprocess.check_output(["git", "ls-files", "--deleted", "-z", "--", "game/tests/*.gd.uid"],
                                      cwd=root).decode().split("\0")
    (scratch / "missing-uids.json").write_text(json.dumps([p for p in missing if p]))
    # main's specimens build in an isolated snaprun slot at BASELINE (its own target, seeded and
    # mtime-aligned), so neither build can reuse the other's crates as fresh.
    rc = command(["python3", root / "scripts/lab/labkit/snaprun.py", "--repo", root, "--commit", BASELINE,
                  "--slots", "/build/labd/perf-measure-land-main", "--slot-count", "1",
                  "--seed", root / "target", "--out", scratch / "main",
                  "--artifact", "voxel_specimens=release/examples/voxel_specimens",
                  "--", "cargo", "build", "--release", "-p", "cubarium", "--example", "voxel_specimens"],
                 root, scratch / "build-main.log", dict(os.environ, CARGO_BUILD_JOBS="4"), seconds=3600)
    if rc:
        raise RuntimeError(f"main specimen build rc={rc}")
    shutil.copy2(scratch / "main/artifact/voxel_specimens", scratch / "main-specimens")
    # An earlier version built main into this target: make every file that differs from main
    # newer than any artifact, so the tip's crates rebuild.
    changed = subprocess.check_output(["git", "diff", "--name-only", BASELINE, "HEAD"], cwd=root).decode().split()
    for rel in changed:
        if (root / rel).exists():
            os.utime(root / rel)
    env = dict(os.environ, CARGO_TARGET_DIR=str(root / "target"), CARGO_BUILD_JOBS="4")
    env["CUBARIUM_BUILD_REV"] = tip
    for name, argv in [
        ("tip", ["cargo", "build", "--release", "-p", "cubarium", "--example", "voxel_specimens"]),
        ("extension", ["bash", "scripts/build-godot-ext.sh", "--release"]),
    ]:
        rc = command(argv, root, scratch / f"build-{name}.log", env, seconds=3600)
        if rc:
            raise RuntimeError(f"{name} build rc={rc}")
    (scratch / "commits.json").write_text(json.dumps({"main": BASELINE, "tip": tip}, indent=2) + "\n")


def run(root, scratch, out):
    out.mkdir(parents=True, exist_ok=True)
    failures = []
    results = []

    def step(name, argv, env=None):
        log = out / f"{name}.log"
        try:
            rc = command(argv, root, log, env)
        except subprocess.TimeoutExpired:
            rc = 124
        results.append(f"{name}: rc={rc} ({log.name})")
        if rc:
            failures.append(name)
        return rc

    # Every simulation child inherits one L3 group; the job itself contains only
    # sequential instances. Hidden Godot runs use Xvfb, never the desktop.
    pin = ["scripts/run-study.py", "--slot", "0", "--"]
    hidden = ["scripts/hidden.sh", "scripts/run-game.sh"]
    common = dict(os.environ, CUBARIUM_CPUS="", CUBARIUM_GODOT_GPU="0",
                  CUBARIUM_RENDER_TIMING="1", CUBARIUM_HIDDEN_SCREEN="160x90")
    common.pop("CUBARIUM_WALK_DIAG", None)
    common.pop("CUBARIUM_FRAME_HANDOFF_FAULT", None)
    common.pop("CUBARIUM_FRAME_LOG", None)
    for test in ["world_view_handoff_test", "bridge_reuse_test", "view_fit_test", "free_cam_test",
                 "free_cam_stream_test", "free_cam_input_test", "thumbnail_release_test", "frame_log_test"]:
        env = dict(common, XDG_DATA_HOME=str(out / "test-data"), XDG_CACHE_HOME=str(out / "cache"))
        rc = step(test, pin + hidden + ["--headless", "--script", f"res://tests/{test}.gd"], env)
        text = (out / f"{test}.log").read_text(errors="replace")
        if not rc and (not re.search(r"^PASS ", text, re.M) or re.search(r"^FAIL |SCRIPT ERROR", text, re.M)):
            failures.append(test + " assertions")
    step("gpu-setup", pin + hidden + ["--resolution", "160x90", "--script",
         "res://tests/world_view_handoff_gpu_test.gd"], common)

    # The small headless arm checks all perf_ab phases and the CPU path's log.
    # Vulkan arms exercise the same handoff gate used to land main, including
    # verify and an injected download failure; their frame logs must name GPU frames.
    for name, mode, fault, headless in [
        ("64x64", "cpu", "", True),
        ("gpu", "gpu", "", False),
        ("verify", "verify", "", False),
        ("fault", "gpu", "download:300", False),
    ]:
        arm = out / name
        arm.mkdir()
        env = dict(common, XDG_DATA_HOME=str(arm / "data"), XDG_CACHE_HOME=str(out / "cache"),
                   CUBARIUM_PIPELINE_CACHE=str(out / "pipelines"),
                   __GL_SHADER_DISK_CACHE_PATH=str(out / "nvidia"),
                   CUBARIUM_FRAME_HANDOFF=mode, CUBARIUM_FRAME_HANDOFF_FAULT=fault,
                   CUBARIUM_FRAME_LOG=str(arm / "frame_log.jsonl"))
        display = ["--headless", "--resolution", "64x64"] if headless else ["--resolution", "160x90"]
        rc = step(name, pin + hidden + display + ["--script", "res://tests/perf_ab.gd", "--",
                  "--saves", str(arm / "saves"), "--out", str(arm / "perf.json"),
                  "--settle-s", "6", "--phase-s", "6", "--particles", "high"], env)
        shutil.copyfile(out / f"{name}.log", arm / "perf.log")
        if not rc:
            try:
                data = json.loads((arm / "perf.json").read_text())
                phases = {r["phase"] for r in data["phases"]}
                if data["info"]["exit"] or not {"fixed_fit_still", "fixed_zoom4_still", "free_far_still", "free_close_still"} <= phases:
                    raise ValueError("missing successful fixed/free phases")
                rows = [json.loads(line) for line in (arm / "frame_log.jsonl").read_text().splitlines()]
                paths = {r["frame_path"] for r in rows if r["took"]}
                expected = {"cpu"} if headless else {"cpu", "gpu"} if name == "fault" else {"gpu"}
                if not expected <= paths:
                    raise ValueError(f"frame-log paths {paths}, expected {expected}")
                for row in rows:
                    if not {"handoff_service_ms", "handoff_upload_ms", "cpu_upload_ms", "take_ms", "upload_ms", "passes"} <= row.keys():
                        raise ValueError("missing frame-log timers")
                results.append(f"{name}: {len(rows)} JSONL lines; frame paths {sorted(paths)}; zoom assertions passed")
            except (OSError, KeyError, ValueError) as error:
                failures.append(f"{name}: {error}")

    # The gate lives in game/tests on main (there is no scripts/lab copy).
    step("handoff-gate", ["python3", "game/tests/handoff_gate.py", str(out),
         "--gpu", "gpu", "--verify", "verify", "--fault", "fault", "--cpu", "64x64"], common)
    step("perf-table", ["python3", "game/tests/perf_ab_table.py", str(out),
         "64x64", "gpu", "verify", "fault"], common)

    for name, binary in [("main", scratch / "main-specimens"),
                         ("tip", root / "target/release/examples/voxel_specimens")]:
        step(f"specimens-{name}", pin + [str(binary), "--gpu", "--px", "7", "--lit",
             str(out / f"specimens-{name}.png")], common)
    try:
        base = (out / "specimens-main.png").read_bytes()
        tip = (out / "specimens-tip.png").read_bytes()
        same = base == tip
        results.append(f"specimens: {'IDENTICAL' if same else 'DIFFERENT'} bytes; main SHA256={hashlib.sha256(base).hexdigest()}; tip SHA256={hashlib.sha256(tip).hexdigest()}")
        if not same:
            failures.append("specimen pixels differ; inspect specimens-main.png and specimens-tip.png")
    except OSError as error:
        failures.append(f"specimen comparison: {error}")
    shutil.copyfile(scratch / "commits.json", out / "commits.json")
    for name in ["build-main.log", "build-tip.log", "build-extension.log"]:
        shutil.copyfile(scratch / name, out / name)
    reason = "PASS: all checks" if not failures else "FAILED: " + "; ".join(failures)
    (out / "summary.txt").write_text("\n".join(results + [reason]) + "\n")
    (out / "DONE").write_text(reason + "\n")
    # These are this job's temporary source/build and cache files only.
    restore_missing_uids(root, scratch)
    shutil.rmtree(scratch)
    for path in [out / "cache", out / "pipelines", out / "nvidia", out / "test-data"]:
        if path.exists():
            shutil.rmtree(path)
    for arm in ["64x64", "gpu", "verify", "fault"]:
        for name in ["data", "saves"]:
            path = out / arm / name
            if path.exists():
                shutil.rmtree(path)
    print(reason, flush=True)
    return 1 if failures else 0


def restore_missing_uids(root, scratch):
    # Import can regenerate files already absent before this task. Preserve those
    # pre-existing deletions by removing only the importer's newly generated files.
    record = scratch / "missing-uids.json"
    if record.exists():
        for relative in json.loads(record.read_text()):
            (root / relative).unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=["prepare", "run"])
    parser.add_argument("root", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("tip")
    args = parser.parse_args()
    root = args.root.resolve()
    actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
    if actual != args.tip:
        raise RuntimeError(f"worktree changed: expected {args.tip}, got {actual}")
    scratch = root / "runs/perf-measure-land-build"
    try:
        if args.phase == "prepare":
            prepare(root, scratch, args.tip)
            return 0
        return run(root, scratch, args.out)
    except Exception as error:
        args.out.mkdir(parents=True, exist_ok=True)
        reason = f"FAILED: {args.phase}: {error} (build logs: {scratch})\n"
        (args.out / "summary.txt").write_text(reason)
        (args.out / "DONE").write_text(reason)
        raise
    finally:
        restore_missing_uids(root, scratch)


if __name__ == "__main__":
    raise SystemExit(main())
