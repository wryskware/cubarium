#!/usr/bin/env python3
"""Run through labd: checks, fauna tests, and a small profile-feature on/off fixture."""
import argparse
from pathlib import Path
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    root = Path(__file__).resolve().parents[2]

    def run(command, name):
        print(f"{name}: {' '.join(map(str, command))}", flush=True)
        with (args.out / f"{name}.log").open("w") as log:
            subprocess.run(list(map(str, command)), cwd=root, stdout=log, stderr=subprocess.STDOUT, check=True)

    run(["cargo", "check", "--workspace", "--all-targets"], "check-workspace")
    run(["cargo", "check", "-p", "cubarium-gpu", "-p", "cubarium", "--features", "cubarium/rtx", "--all-targets"], "check-rtx")
    run(["cargo", "nextest", "run", "--no-fail-fast", "-p", "cubarium-voxel-fauna", "--features", "profile"], "fauna-tests")
    for mode, features in [("off", []), ("on", ["--features", "profile"])]:
        run(["cargo", "build", "-p", "cubarium-voxel-fauna", "--example", "act_profile_fixture", *features], f"build-{mode}")
        run(["python3", root / "scripts/run-study.py", "--slot", "1", "--",
             root / "target/debug/examples/act_profile_fixture", args.out / mode], f"fixture-{mode}")
    for layer in ["world", "flora", "fauna"]:
        a = (args.out / "off" / f"{layer}.bin").read_bytes()
        b = (args.out / "on" / f"{layer}.bin").read_bytes()
        if a != b:
            raise RuntimeError(f"profile on/off {layer} state differs")
    # Also require active timers and each fixture's actual movement lane.
    text = (args.out / "fixture-on.log").read_text()
    for item in ["stage=motion_wall", "stage=serial_wall", "stage=drive_brain", "stage=glider", "stage=eat"]:
        if item not in text:
            raise RuntimeError(f"fixture did not exercise {item}")
    if "fauna-act:" in (args.out / "fixture-off.log").read_text():
        raise RuntimeError("profile-off build emitted act instrumentation")
    (args.out / "PASS").write_text("both cargo checks, fauna tests, exact on/off fixture state equality; timer coverage present\n")
    print("PASS: both cargo checks, fauna tests, profile on/off saved layers identical", flush=True)


if __name__ == "__main__":
    main()
