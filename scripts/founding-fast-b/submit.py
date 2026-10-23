#!/usr/bin/env python3
"""FOUNDING-FAST-B: pin this branch's tip and submit the evidence once; never wait or poll.

builds (desktop): base (main before the change) and tip voxel_census, serially;
parity (desktop): the nine strip presets, simulate byte-identical and direct founding (needs builds);
profile (eidolon): founding time, both modes, 512² and 1024² seed 1 (tick_profile, labd-built);
census (eidolon): founded water and founders, both modes, plus 30 live minutes (voxel_census);
stills (desktop, 5080 lane): founded 512² and wide seed 1, simulate against direct (free_water_capture).
"""
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
MAIN = Path("/home/wrysk/wryskware/cubarium")
sys.path.insert(0, str(MAIN / "scripts/lab"))
from labkit.store import Paths  # noqa: E402

S = ROOT / "scripts/founding-fast-b"
OUT = MAIN / "runs/founding-fast-b-2026-10-23"
base = subprocess.check_output(["git", "rev-parse", sys.argv[1] if len(sys.argv) > 1 else "abad283d"], cwd=ROOT, text=True).strip()
tip = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
assert not subprocess.check_output(["git", "status", "--porcelain", "--untracked-files=no"], cwd=ROOT, text=True).strip(), "commit first"
specs = OUT / "specs"
specs.mkdir(parents=True, exist_ok=True)
key = lambda name: f"founding-fast-b:{tip}:{name}"
local = dict(kind="command", hosts=["desktop"], l3=False, cwd=str(ROOT), done_marker="DONE", retries=0)
remote = dict(kind="command", hosts=["eidolon"], gpu=False, l3=False, done_marker="DONE", retries=0, priority=1)
binary = lambda name, **kw: dict(tree=str(ROOT), commit=tip, name=name, package="cubarium", example=name, dirty=False, pinned=True, **kw)
study = str(ROOT / "scripts/run-study.py")
jobs = [
    ("builds", dict(local, name=f"ffb-builds-{tip[:8]}", threads=8, mem_gb=16, est_h=0.4, timeout_h=2,
                    argv=["bash", str(S / "builds.sh"), base, tip, "{out}", "{lab}/snaprun.py", str(Paths.from_env().cache)],
                    produces={key("base"): "base/artifact/voxel_census", key("voxel_census"): "tip/artifact/voxel_census"})),
    ("parity", dict(local, name=f"ffb-parity-{tip[:8]}", threads=4, mem_gb=16, est_h=1.5, timeout_h=5,
                    inputs=[key("base"), key("voxel_census")],
                    argv=["bash", str(S / "parity.sh"), "{input:" + key("base") + "}", "{input:" + key("voxel_census") + "}", "{out}"])),
    ("profile", dict(remote, name=f"ffb-profile-{tip[:8]}", threads=24, mem_gb=30, rlimit_as_gb=40, est_h=1.0, timeout_h=4,
                     out=str(OUT / "profile"), binary=binary("tick_profile"),
                     files={str(S / "profile.py"): "{job}/inputs/profile.py", str(S / "common.py"): "{job}/inputs/common.py",
                            str(ROOT / "config/desktop/terrarium-wide.toml"): "{job}/inputs/terrarium-wide.toml",
                            study: "{job}/inputs/run-study.py"},
                     argv=["python3", "{job}/inputs/profile.py", "--bin", "{bin}", "--config", "{job}/inputs/terrarium-wide.toml",
                           "--study", "{job}/inputs/run-study.py", "--out", "{out}"])),
    ("census", dict(remote, name=f"ffb-census-{tip[:8]}", threads=24, mem_gb=30, rlimit_as_gb=40, est_h=1.2, timeout_h=5,
                    out=str(OUT / "census"), binary=binary("voxel_census"),
                    files={str(S / "census.py"): "{job}/inputs/census.py", str(S / "common.py"): "{job}/inputs/common.py",
                           str(ROOT / "config/desktop/terrarium-512.toml"): "{job}/inputs/terrarium-512.toml",
                           str(ROOT / "config/desktop/terrarium-wide.toml"): "{job}/inputs/terrarium-wide.toml",
                           study: "{job}/inputs/run-study.py"},
                    argv=["python3", "{job}/inputs/census.py", "--bin", "{bin}", "--c512", "{job}/inputs/terrarium-512.toml",
                          "--wide", "{job}/inputs/terrarium-wide.toml", "--study", "{job}/inputs/run-study.py", "--out", "{out}"])),
    ("stills", dict(local, name=f"ffb-stills-{tip[:8]}", threads=8, mem_gb=20, est_h=0.75, timeout_h=3,
                    binary=binary("free_water_capture", features=["rtx"]),
                    argv=["bash", str(S / "stills.sh"), "{bin}", "{out}"],
                    gpu="5080", vram_gb=4, env={"MESA_VK_DEVICE_SELECT": "10de:2c02!", "CUBARIUM_GPU": "5080"})),
]
manifest = dict(base=base, tip=tip, output=str(OUT), stills=str(MAIN / "art/gen/runs/founding-fast-b-2026-10-23"), jobs={})
for name, spec in jobs:
    if len(sys.argv) > 2 and name not in sys.argv[2:]:
        continue
    path = specs / f"{name}.json"
    path.write_text(json.dumps(spec, indent=2) + "\n")
    r = subprocess.run([str(MAIN / "scripts/lab/lab"), "submit", str(path)], cwd=ROOT, text=True, capture_output=True)
    job = (r.stdout.strip().splitlines() or [""])[-1]
    manifest["jobs"][name] = job or ("FAILED: " + r.stderr.strip()[-300:])
    print(f"{name}: {manifest['jobs'][name]}", flush=True)
    (OUT / "jobs.json").write_text(json.dumps(manifest, indent=2) + "\n")
print(f"manifest: {OUT / 'jobs.json'}")
