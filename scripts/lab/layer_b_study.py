#!/usr/bin/env python3
"""Layer B's measurement gate. Run only as the labd spec's two phases.

Allocation and the picture stay unchanged (art direction:
design/art-direction/Cubarium_Art_Direction_v0.1.md). No unsafe code is added.
Each child is bounded to 30 minutes (the job, not an agent, waits); no polling.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys


def run(argv, log, **kwargs):
    with log.open("w") as output:
        subprocess.run(argv, stdout=output, stderr=subprocess.STDOUT,
                       check=True, timeout=1800, **kwargs)


def main():
    phase, output = sys.argv[1:]
    output = Path(output)
    output.mkdir(parents=True, exist_ok=True)
    root = Path(__file__).resolve().parents[2]
    os.chdir(root)
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    if commit != os.environ["LAYER_B_COMMIT"]:
        raise RuntimeError("worktree commit changed after submission")
    subprocess.run(["git", "diff", "--quiet", "HEAD", "--"], check=True, timeout=270)
    if phase == "prebuild":
        checks = {}
        for name, argv in [
            ("workspace", ["cargo", "check", "--workspace", "--all-targets"]),
            ("rtx", ["cargo", "check", "-p", "cubarium", "--features", "rtx", "--all-targets"]),
        ]:
            try:
                run(argv, output / f"check-{name}.log")
                checks[name] = "passed"
            except (subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
                checks[name] = str(error)
        (output / "checks.json").write_text(json.dumps(checks, indent=2) + "\n")
        run(["cargo", "build", "-p", "cubarium-godot"], output / "build-godot.log")
        run(["cargo", "test", "-p", "cubarium-gpu", "--lib", "--no-run",
             "--message-format=json"], output / "build-tests.log")
        tests = []
        for line in (output / "build-tests.log").read_text().splitlines():
            if not line.startswith("{"):
                continue
            message = json.loads(line)
            if (message.get("reason") == "compiler-artifact"
                    and message.get("profile", {}).get("test") and message.get("executable")):
                tests.append(message["executable"])
        if len(tests) != 1:
            raise RuntimeError(f"expected one GPU library test executable: {tests}")
        (output / "build.json").write_text(json.dumps({"commit": commit, "test": tests[0]}) + "\n")
        # This worktree's game/bin only; never touch the main checkout's game/bin.
        (root / "game/bin").mkdir(exist_ok=True)
        shutil.copy2(root / "target/debug/libcubarium_godot.so", root / "game/bin/libcubarium_godot.so")
        if any(status != "passed" for status in checks.values()):
            raise RuntimeError(f"required cargo checks failed: {checks}")
        return
    if phase != "run":
        raise ValueError(phase)
    build = json.loads((output / "build.json").read_text())
    # GPU tests execute only here, after labd admits the 5080 phase.
    test_env = dict(os.environ)
    test_env.pop("CUBARIUM_LAYER_B_STUDY", None)
    run([build["test"], "render_core::core_tests::life::", "--test-threads=1", "--nocapture"],
        output / "life-tests.log", env=test_env)
    godot = shutil.which("godot") or shutil.which("godot4")
    if godot is None:
        raise RuntimeError("Godot executable missing")
    run([godot, "--headless", "--path", "game", "--editor", "--import", "--quit"],
        output / "godot-import.log", env=test_env)
    env = dict(os.environ, CUBARIUM_LAYER_B_STUDY=str(output / "frequency.json"))
    run([sys.executable, "scripts/run-study.py", "--slot", "0", "--", godot,
         "--headless", "--path", "game", "--resolution", "1920x1080",
         "--script", "res://tests/perf_ab.gd", "--", "--saves", str(output / "saves"),
         "--out", str(output / "perf.json"), "--layer-b-frequency"],
        output / "frequency.log", env=env)
    frequency = json.loads((output / "frequency.json").read_text())
    if frequency["wall_s"] < 60 or frequency["frames"] == 0 or frequency["animal_frames"] == 0:
        raise RuntimeError("measurement did not cover sixty seconds of a live animal world")
    result = {"commit": commit, "life_tests": "passed", "frequency": frequency,
              "next": "STOP: frequency exceeds 30%" if frequency["stop_lazy_allocation"]
              else "measurement gate passed; allocation change may now be implemented"}
    (output / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result), flush=True)


if __name__ == "__main__":
    main()
