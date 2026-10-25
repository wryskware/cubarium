#!/usr/bin/env python3
"""labd-only EXIT-JOIN check: CPU prebuild, then three cold one-frame exits per arm."""

import json
import os
from pathlib import Path
import resource
import subprocess
import sys


PROBE = "crates/cubarium/examples/warm_exit_probe.rs"
GUARD = "    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;\n"


def base_build(repo, fixed):
    """Add only the identical diagnostic to labd's base snapshot, without the new guard."""
    source = subprocess.check_output(["git", "-C", repo, "show", f"{fixed}:{PROBE}"], text=True)
    assert source.count(GUARD) == 1
    probe = Path(PROBE)
    assert not probe.exists(), "the base snapshot already has this diagnostic"
    probe.write_text(source.replace(GUARD, ""))
    try:
        subprocess.run(["cargo", "build", "-p", "cubarium", "--features", "rtx",
                        "--example", "warm_exit_probe"], check=True)
    finally:
        probe.unlink()


def prebuild(repo, fixed, base, build):
    repo, build = Path(repo).resolve(), Path(build).resolve()
    script = str(Path(__file__).resolve())
    for arm, commit in (("fixed", fixed), ("base", base)):
        command = ["cargo", "build", "-p", "cubarium", "--features", "rtx",
                   "--example", "warm_exit_probe"]
        if arm == "base":
            command = [sys.executable, script, "base-build", str(repo), fixed]
        subprocess.run([
            sys.executable, str(repo / "scripts/lab/labkit/snaprun.py"),
            "--repo", str(repo), "--commit", commit,
            "--slots", "/build/labd/slots", "--slot-count", "4",
            "--seed", str(repo / "target"), "--profile", "debug",
            "--artifact", "warm_exit_probe=debug/examples/warm_exit_probe",
            "--out", str(build / arm), "--", *command,
        ], check=True)


def run(build, out):
    build, out = Path(build).resolve(), Path(out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    results = []
    for arm in ("base", "fixed"):
        for trial in range(1, 4):
            trial_dir = out / f"{arm}-{trial}"
            trial_dir.mkdir()
            env = os.environ | {
                # Each process gets fresh application and driver caches.
                "CUBARIUM_PIPELINE_CACHE": str(trial_dir / "pipeline-cache"),
                "__GL_SHADER_DISK_CACHE_PATH": str(trial_dir / "driver-cache"),
                "XDG_CACHE_HOME": str(trial_dir / "xdg-cache"),
                "MESA_SHADER_CACHE_DIR": str(trial_dir / "mesa-cache"),
                "RAYON_NUM_THREADS": "4",
            }
            for key in ("CUBARIUM_PIPELINE_CACHE", "__GL_SHADER_DISK_CACHE_PATH",
                        "XDG_CACHE_HOME", "MESA_SHADER_CACHE_DIR"):
                Path(env[key]).mkdir()
            with (trial_dir / "process.log").open("w") as log:
                completed = subprocess.run([
                    sys.executable, str(Path(__file__).resolve().parents[1] / "run-study.py"),
                    "--slot", str(trial - 1), "--",
                    "timeout", "270", str(build / arm / "artifact/warm_exit_probe"),
                ], env=env, stdout=log, stderr=subprocess.STDOUT)
            text = (trial_dir / "process.log").read_text()
            result = dict(arm=arm, trial=trial, rc=completed.returncode,
                          shell_rc=128 - completed.returncode if completed.returncode < 0 else completed.returncode,
                          fallback_in_flight="fallback_threads=1" in text)
            results.append(result)
            (out / "results.json").write_text(json.dumps(results, indent=2) + "\n")
            print(json.dumps(result), flush=True)
    fixed = [row for row in results if row["arm"] == "fixed"]
    if not all(row["rc"] == 0 and row["fallback_in_flight"] for row in fixed):
        (out / "FAILED").write_text("fixed arm must exit 0 after exercising an in-flight fallback\n")
        raise SystemExit(1)
    (out / "DONE").write_text("three fixed exits passed; base return codes are in results.json\n")


if __name__ == "__main__":
    {"base-build": base_build, "prebuild": prebuild, "run": run}[sys.argv[1]](*sys.argv[2:])
