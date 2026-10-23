#!/usr/bin/env python3
"""A finite labd chain: build/check -> GPU tests/smoke -> stills -> ring ABA/4K.

Each stage submits its successor only after its required binary exists. No polling,
sleeping, background processes, or dependent keys without registered recipes.
Run `run.py build|gpu|stills|timing LAB_OUT TIP_SHA`. Jobs pin the exact tip SHA.
"""
import csv
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path("/home/wrysk/wryskware/cubarium")
TREE = ROOT / ".claude/worktrees/wrap-haze"
HERE = TREE / "scripts/studies/torus-haze"
RUN = ROOT / "runs/wrap-haze-2026-10-23"
ART = ROOT / "art/gen/runs/torus-haze-2026-10-23"
BASE = "c58d6b97"
LAB = ROOT / "scripts/lab/lab"
SNAP = ROOT / "scripts/lab/labkit/snaprun.py"
SAVE = ROOT / "runs/wrap-core-2026-10-23/torus512/save"
RING = ROOT / "runs/wrap-core-2026-10-23/census/base/s1/save"
CONFIG = TREE / "config/desktop/terrarium-512.toml"


def run(argv, *, cwd=None, log=None, limit=7200):
    print("+", " ".join(map(str, argv)), flush=True)
    if log:
        log.parent.mkdir(parents=True, exist_ok=True)
        with log.open("w") as stream:
            subprocess.run(list(map(str, argv)), cwd=cwd, check=True, stdout=stream, stderr=subprocess.STDOUT, timeout=limit)
    else:
        subprocess.run(list(map(str, argv)), cwd=cwd, check=True, timeout=limit)


def snapshot(sha, out, command, artifacts=()):
    argv = [sys.executable, SNAP, "--repo", TREE, "--commit", sha,
            "--slots", "/build/labd/slots", "--slot-count", "4", "--slot-wait-s", "900",
            "--seed", TREE / "target", "--profile", "debug", "--out", out]
    for name in artifacts:
        argv += ["--artifact", f"{name}=release/examples/{name}"]
    run(argv + ["--"] + command)


def submit(stage, sha, gpu, vram=None):
    spec = dict(kind="command", name=f"wrap-haze-{stage}",
                argv=[sys.executable, str(HERE / "run.py"), stage, "{out}", sha],
                hosts=["desktop"], threads=4, mem_gb=24, gpu=gpu,
                est_h=0.5, timeout_h=3, done_marker="DONE", priority=10,
                env={"CARGO_BUILD_JOBS": "4"})
    if gpu is True:
        spec["env"]["MESA_VK_DEVICE_SELECT"] = "10de:2b85!"
    if vram is not None:
        spec["vram_gb"] = vram
    if gpu is True and stage == "stills":
        # Stills need no clean timing: they may stack on the 5090 (labd gpu_share, 7750d449).
        spec.update(gpu_share=True, vram_gb=8)
    path = RUN / f"{stage}.json"
    path.write_text(json.dumps(spec, indent=2) + "\n")
    result = subprocess.run([LAB, "submit", path], check=True, capture_output=True, text=True)
    job = result.stdout.strip().splitlines()[-1]
    with (RUN / "jobs.tsv").open("a") as stream:
        stream.write(f"{stage}\t{job}\n")
    # The event read is a one-shot handback check, never a waiter.
    events = subprocess.run([LAB, "events", "--job", job, "-n", "12"], capture_output=True, text=True, check=True)
    (RUN / f"{stage}-events.txt").write_text(events.stdout + events.stderr)
    if '"aborted"' in events.stdout or " aborted " in events.stdout:
        raise RuntimeError(f"dependent job aborted: {job}")
    print(f"submitted {stage}: {job}", flush=True)


def build_side(which):
    """Runs inside snaprun's leased checkout; one Cargo invocation at a time."""
    if which == "base":
        # The identical evidence helper is overlaid only in the disposable base slot.
        shutil.copy2(TREE / "crates/cubarium-gpu/examples/haze_constants.rs", "crates/cubarium-gpu/examples/haze_constants.rs")
    if which == "tip":
        run(["cargo", "check", "--workspace", "--all-targets"], log=RUN / "check-workspace.log")
        run(["cargo", "check", "-p", "cubarium-gpu", "-p", "cubarium", "--features", "cubarium/rtx", "--all-targets"], log=RUN / "check-rtx.log")
        run(["cargo", "run", "-p", "cubarium-voxel-sim", "--example", "params", "--", "--write", "design/parameters.md"], log=RUN / "parameters.log")
        run(["git", "diff", "--exit-code", "--", "design/parameters.md"], log=RUN / "parameters-diff.log")
    run(["cargo", "run", "-p", "cubarium-gpu", "--features", "rtx", "--example", "haze_constants", "--", RUN / f"constants-{which}.txt"], log=RUN / f"constants-{which}.log")
    if which == "base":
        run(["target/debug/examples/haze_constants", RUN / "constants-base2.txt"], log=RUN / "constants-base2.log")
    examples = ["far512_capture", "voxel_census"]
    if which == "tip":
        examples.append("haze_capture")
    argv = ["cargo", "build", "--release", "-p", "cubarium", "--features", "rtx"]
    for name in examples:
        argv += ["--example", name]
    run(argv, log=RUN / f"build-{which}.log")


def captured(binary, output, config, save, *args):
    output.mkdir(parents=True, exist_ok=True)
    # Each capture owns one multithreaded frozen simulation and inherits one L3 group.
    run([ROOT / "scripts/run-study.py", "--slot", "1", "--", binary, output, config, save, *args],
        cwd=ROOT, log=output / "capture.log")


def sheet():
    from PIL import Image, ImageDraw, ImageFont
    font = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans.ttf", 34)
    small = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans.ttf", 27)
    cw, ch, band = 640, 360, 90
    image = Image.new("RGB", (cw * 4, (ch + band) * 3), "#11151e")
    draw = ImageDraw.Draw(image)
    for y, view in enumerate(("horizon", "mid-far", "full-down")):
        for x, arm in enumerate(("today", "0.75", "1.0", "1.5")):
            at = (x * cw, y * (ch + band))
            draw.text((at[0] + 16, at[1] + 5), "Today: capped haze" if arm == "today" else f"D_full = {arm} world widths", font=font, fill="white")
            draw.text((at[0] + 16, at[1] + 49), view, font=small, fill="#cbd8ee")
            with Image.open(ART / "panels" / f"{view}-{arm}.png") as panel:
                image.paste(panel.resize((cw, ch), Image.Resampling.LANCZOS).convert("RGB"), (at[0], at[1] + band))
    image.save(ART / "comparison-sheet.png")


def timing_report():
    with (RUN / "4k/timing.csv").open(newline="") as stream:
        rows = list(csv.DictReader(stream))
    lines = []
    for view in ("horizon", "mid-far"):
        a, b, a2 = [next(r for r in rows if r["view"] == view and r["arm"] == arm) for arm in ("unculled", "culled", "unculled2")]
        base = (float(a["frame_ms"]) + float(a2["frame_ms"])) / 2
        tip = float(b["frame_ms"])
        lines.append(f"{view}: {base:.3f} -> {tip:.3f} ms, saves {base-tip:.3f} ms ({100*(base-tip)/base:.1f}%); laps {b['laps_before']} -> {b['laps_after']}; mesh {a['mesh_laps']} -> {b['mesh_laps']}")
    (RUN / "savings.txt").write_text("\n".join(lines) + "\n")


def main(stage, out, sha):
    RUN.mkdir(parents=True, exist_ok=True)
    out.mkdir(parents=True, exist_ok=True)
    if stage.startswith("build-"):
        build_side(stage[6:])
        return
    if stage == "build":
        # Executables stay in labd's task output, rather than in the evidence folder.
        (RUN / "binaries.json").write_text(json.dumps(dict(base=str(out / "base-build/artifact"), tip=str(out / "tip-build/artifact")), indent=2) + "\n")
    binaries = json.loads((RUN / "binaries.json").read_text())
    base, tip = Path(binaries["base"]), Path(binaries["tip"])
    if stage == "build":
        full_base = subprocess.check_output(["git", "-C", TREE, "rev-parse", BASE], text=True).strip()
        (RUN / "commits.json").write_text(json.dumps(dict(base=full_base, tip=sha), indent=2) + "\n")
        snapshot(full_base, base.parent, [sys.executable, HERE / "run.py", "build-base", str(out), sha], ["far512_capture", "voxel_census"])
        snapshot(sha, tip.parent, [sys.executable, HERE / "run.py", "build-tip", str(out), sha], ["far512_capture", "voxel_census", "haze_capture"])
        assert (RUN / "constants-base.txt").read_bytes() == (RUN / "constants-tip.txt").read_bytes() == (RUN / "constants-base2.txt").read_bytes(), "ring constants differ"
        (RUN / "constants-ABA.txt").write_text("PASS base=tip=base2; all 4096 ring masks, every composed module\n")
        run(["bash", HERE / "strip.sh", base / "voxel_census", tip / "voxel_census", out], limit=7200)
        submit("gpu", sha, True)
    elif stage == "gpu":
        # Each touched crate once; these include shader, haze-curve and lap-distance tests.
        snapshot(sha, RUN / "tests", ["cargo", "nextest", "run", "-p", "cubarium", "-p", "cubarium-gpu", "-p", "cubarium-voxel", "-p", "cubarium-voxel-sim", "--features", "cubarium/rtx", "--no-fail-fast"], [])
        captured(tip / "haze_capture", RUN / "smoke", CONFIG, SAVE, "160", "90", "smoke")
        submit("stills", sha, True, 8)
    elif stage == "stills":
        captured(tip / "haze_capture", ART, CONFIG, SAVE, "1280", "720", "stills")
        sheet()
        submit("timing", sha, True)
    elif stage == "timing":
        from PIL import Image, ImageChops
        os.environ["FAR_REF"] = "0"
        for arm, binary in (("base", base / "far512_capture"), ("tip", tip / "far512_capture"), ("base2", base / "far512_capture")):
            captured(binary, RUN / "ring-aba" / arm, TREE / "config/desktop/terrarium.toml", RING, "wide", "1280", "720")
        files = sorted((RUN / "ring-aba/base/panels").glob("*.png"))
        assert files, "missing ring panels"
        for arm in ("tip", "base2"):
            assert sorted(p.name for p in (RUN / f"ring-aba/{arm}/panels").glob("*.png")) == [p.name for p in files], "ring panel sets differ"
            for p in files:
                with Image.open(p) as a, Image.open(RUN / f"ring-aba/{arm}/panels" / p.name) as b:
                    assert a.size == b.size and ImageChops.difference(a.convert("RGB"), b.convert("RGB")).getbbox() is None, f"ring pixels differ: {arm}/{p.name}"
        (RUN / "ring-ABA.txt").write_text(f"PASS {len(files)} panels pixel-identical base=tip=base2\n")
        captured(tip / "haze_capture", RUN / "4k", CONFIG, SAVE, "3840", "2160", "timing")
        timing_report()
        (RUN / "DONE").write_text("PASS checks, touched crates, constants, strip saves, stills, ring ABA and isolated 4K lap culling\n")
    else:
        raise ValueError(stage)
    (out / "DONE").write_text(f"{stage} complete\n")


if __name__ == "__main__":
    stage, lab_out, tip_sha = sys.argv[1:]
    try:
        main(stage, Path(lab_out), tip_sha)
    except Exception as error:
        RUN.mkdir(parents=True, exist_ok=True)
        (RUN / "FAILED").write_text(f"{stage}: {error}\n")
        raise
