"""Build the observation tool against the same locked crates and features as voxel_census.

Run inside a cargo build slot, with the requested executable path as the sole argument.
"""
import argparse
import json
from pathlib import Path
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    output = parser.parse_args().output.resolve()
    source = Path(__file__).resolve().with_name("grazer_budget.rs")
    root = source.parents[2]
    build = subprocess.run(
        ["cargo", "build", "--release", "--locked", "-p", "cubarium", "--example",
         "voxel_census", "--message-format=json-render-diagnostics"],
        cwd=root, stdout=subprocess.PIPE, text=True, check=True,
    )
    required = {"cubarium_voxel_fauna", "cubarium_voxel_flora", "cubarium_voxel_sim"}
    libraries = {}
    for line in build.stdout.splitlines():
        message = json.loads(line)
        if message["reason"] != "compiler-artifact":
            continue
        name = message["target"]["name"]
        if name in required:
            for file in message["filenames"]:
                if file.endswith(".rlib"):
                    libraries[name] = Path(file)
    if required != libraries.keys():
        raise SystemExit(f"missing Cargo artifacts: {sorted(required - libraries.keys())}")
    deps = libraries["cubarium_voxel_sim"].parent
    args = ["rustc", "--edition=2024", "-C", "opt-level=3", "-C", "strip=debuginfo",
            "-L", f"dependency={deps}"]
    for name, file in sorted(libraries.items()):
        args.extend(["--extern", f"{name}={file}"])
    subprocess.run([*args, source, "-o", output], cwd=root, check=True)


if __name__ == "__main__":
    main()
