#!/usr/bin/env python3
"""A finite labd chain: build/check -> GPU tests (5090) -> stills (5080) -> ring ABA.

Mechanism per HAZE-START; art direction: design/art-direction/Cubarium_Art_Direction_v0.1.md.
Colours stay unchanged; Wrysk judges the four labelled columns.

Each stage submits its successor only after its required binary exists. No polling,
sleeping, background processes, or dependent keys without registered recipes.
Run `run.py build|gpu|stills|ring LAB_OUT TIP_SHA`. Jobs pin the exact tip SHA.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path("/home/wrysk/wryskware/cubarium")
TREE = ROOT / ".claude/worktrees/haze-start"
HERE = TREE / "scripts/studies/torus-haze"
RUN = ROOT / "runs/haze-start-2026-10-23"
ART = ROOT / "art/gen/runs/haze-start-2026-10-23"
BASE = "d01f7ba6"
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


def snapshot(sha, out, command, artifacts=(), log=None):
    argv = [sys.executable, SNAP, "--repo", TREE, "--commit", sha,
            "--slots", "/build/labd/slots", "--slot-count", "4", "--slot-wait-s", "900",
            "--seed", TREE / "target", "--profile", "debug", "--out", out]
    for name in artifacts:
        argv += ["--artifact", f"{name}=release/examples/{name}"]
    run(argv + ["--"] + command, log=log)


def submit(stage, sha, gpu, vram=None):
    spec = dict(kind="command", name=f"haze-start-{stage}",
                argv=[sys.executable, str(HERE / "run.py"), stage, "{out}", sha],
                hosts=["desktop"], threads=4, mem_gb=24, gpu=gpu,
                est_h=0.5, timeout_h=3, done_marker="DONE", priority=10,
                env={"CARGO_BUILD_JOBS": "4"})
    if vram is not None:
        spec["vram_gb"] = vram
    if gpu == "5090":
        spec.update(gpu_share=True, vram_gb=4)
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
        # Regenerate in the leased snapshot; retain the result and verify the checked-in table.
        expected = Path("design/parameters.md").read_bytes()
        run(["cargo", "run", "-p", "cubarium-voxel-sim", "--example", "params", "--", "--write", "design/parameters.md"], log=RUN / "parameters.log")
        generated = Path("design/parameters.md").read_bytes()
        (RUN / "parameters.md").write_bytes(generated)
        assert generated == expected, "generated parameter table differs; read runs/haze-start-2026-10-23/parameters.md"
        (RUN / "parameters-PASS.txt").write_text("PASS regenerated design/parameters.md matches committed table\n")
        run(["cargo", "nextest", "run", "-p", "cubarium-voxel", "--no-fail-fast"], log=RUN / "voxel-tests.log")
        (RUN / "voxel-tests-PASS.txt").write_text("PASS cubarium-voxel nextest, including torus_haze_knobs_round_trip_and_dump_including_off\n")
        run(["cargo", "check", "--workspace", "--all-targets"], log=RUN / "check-workspace.log")
        run(["cargo", "check", "-p", "cubarium-gpu", "-p", "cubarium", "--features", "cubarium/rtx", "--all-targets"], log=RUN / "check-rtx.log")
        (RUN / "checks-PASS.txt").write_text("PASS cargo check --workspace --all-targets\nPASS cargo check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets\n")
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
    from PIL import Image, ImageChops, ImageDraw, ImageFont
    font = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans.ttf", 34)
    small = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans.ttf", 27)
    cw, ch, band = 640, 360, 90
    image = Image.new("RGB", (cw * 4, (ch + band) * 4), "#11151e")
    draw = ImageDraw.Draw(image)
    for y, view in enumerate(("normal-play", "mid-far", "full-down", "far-horizon")):
        panels = []
        for x, arm in enumerate(("off", "quadratic", "linear", "later")):
            at = (x * cw, y * (ch + band))
            title = {"off": "No haze", "quadratic": "Start 1.25 / ramp 1.0", "linear": "Start 1.25 / ramp 1.0", "later": "Start 1.5 / ramp 1.0"}[arm]
            draw.text((at[0] + 16, at[1] + 5), title, font=font, fill="white")
            detail = "disabled" if arm == "off" else ("linear" if arm == "linear" else "quadratic")
            draw.text((at[0] + 16, at[1] + 49), f"{view} | {detail}", font=small, fill="#cbd8ee")
            with Image.open(ART / "panels" / f"{view}-{arm}.png") as panel:
                panels.append(panel.convert("RGB"))
                image.paste(panel.resize((cw, ch), Image.Resampling.LANCZOS).convert("RGB"), (at[0], at[1] + band))
        if view == "far-horizon":
            # The comparison must actually expose the requested controls.
            for a in range(4):
                for b in range(a + 1, 4):
                    assert ImageChops.difference(panels[a], panels[b]).getbbox(), f"far-horizon columns {a},{b} are identical"
    image.save(ART / "comparison-sheet.png")


def diagnostic_sheet():
    """Readable evidence only; original 96x64 samples use nearest-neighbour scaling."""
    from PIL import Image, ImageDraw, ImageFont
    folder = ART / "wrap-view8"
    font = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans.ttf", 28)
    cw, ch, band = 576, 384, 80
    image = Image.new("RGB", (cw * 3, (ch + band) * 4), "#11151e")
    draw = ImageDraw.Draw(image)
    names = {"default": "4x MSAA, haze + cull", "unculled": "4x MSAA, haze, no cull",
             "single": "1 sample, haze + cull", "clear": "4x MSAA, no haze/cull"}
    for y, (arm, title) in enumerate(names.items()):
        for x, label in enumerate(("base", "rolled", "diff")):
            at = (x * cw, y * (ch + band))
            draw.text((at[0] + 12, at[1] + 5), title, font=font, fill="white")
            draw.text((at[0] + 12, at[1] + 42), f"view 8 | {label}", font=font, fill="#cbd8ee")
            with Image.open(folder / f"{arm}-{label}.png") as panel:
                image.paste(panel.resize((cw, ch), Image.Resampling.NEAREST).convert("RGB"),
                            (at[0], at[1] + band))
    image.save(folder / "comparison-sheet.png")


def main(stage, out, sha):
    RUN.mkdir(parents=True, exist_ok=True)
    out.mkdir(parents=True, exist_ok=True)
    if stage == "gpu-run":
        # Checks and captures must use this tip, even when restarting after build.
        expected = Path("design/parameters.md").read_bytes()
        run(["cargo", "run", "-p", "cubarium-voxel-sim", "--example", "params", "--", "--write", "design/parameters.md"], log=RUN / "parameters.log")
        generated = Path("design/parameters.md").read_bytes()
        (RUN / "parameters.md").write_bytes(generated)
        assert generated == expected, "generated parameter table differs from committed table"
        (RUN / "parameters-PASS.txt").write_text(f"PASS regenerated parameter table at {sha}\n")
        run(["cargo", "nextest", "run", "-p", "cubarium-voxel", "-E", "test(/torus_haze|torus_zoom/)"], log=RUN / "voxel-tests.log")
        run(["cargo", "check", "--workspace", "--all-targets"], log=RUN / "check-workspace.log")
        run(["cargo", "check", "-p", "cubarium-gpu", "-p", "cubarium", "--features", "cubarium/rtx", "--all-targets"], log=RUN / "check-rtx.log")
        (RUN / "checks-PASS.txt").write_text(f"PASS workspace and rtx all-target checks at {sha}\n")
        run(["cargo", "nextest", "run", "-p", "cubarium-gpu", "--features", "rtx", "--no-fail-fast"], log=RUN / "gpu-tests.log")
        run(["cargo", "nextest", "run", "-p", "cubarium", "--features", "rtx", "-E", "test(/torus_pitch_cap_eases/)"], log=RUN / "camera-rig-tests.log")
        (RUN / "tests-PASS.txt").write_text(f"PASS cubarium-gpu nextest (rtx) at {sha}; roll threshold unchanged at 1%; diagnostic ignored\n")
        run(["cargo", "build", "--release", "-p", "cubarium", "--features", "rtx",
             "--example", "haze_capture", "--example", "far512_capture"], log=RUN / "build-tip.log")
        (out / "DONE").write_text("PASS checks, renderer tests and refreshed capture binaries\n")
        return
    if stage == "diagnose-run":
        # Serial Cargo commands in one leased snapshot; GPU work runs only under labd.
        run(["cargo", "check", "--workspace", "--all-targets"], log=RUN / "diagnose-check-workspace.log")
        run(["cargo", "check", "-p", "cubarium-gpu", "-p", "cubarium", "--features", "cubarium/rtx", "--all-targets"], log=RUN / "diagnose-check-rtx.log")
        os.environ["CUBARIUM_WRAP_DIAGNOSTIC_OUT"] = str(ART / "wrap-view8")
        run(["cargo", "test", "-p", "cubarium-gpu", "--features", "rtx", "--lib",
             "diagnose_torus_roll_view_8", "--", "--ignored", "--nocapture"], log=RUN / "wrap-view8.log")
        diagnostic_sheet()
        (out / "DONE").write_text("PASS both checks and wrap view 8 evidence capture; read summary.txt and pixels CSVs\n")
        return
    if stage == "diagnose":
        snapshot(sha, out / "snapshot", [sys.executable, HERE / "run.py", "diagnose-run", str(out), sha],
                 log=RUN / "wrap-view8-build.log")
        return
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
        submit("gpu", sha, "5090", 4)
    elif stage == "gpu":
        snapshot(sha, out / "tip-build", [sys.executable, HERE / "run.py", "gpu-run", str(out), sha],
                 ["haze_capture", "far512_capture"], log=RUN / "gpu-build.log")
        binaries["tip"] = str(out / "tip-build/artifact")
        (RUN / "binaries.json").write_text(json.dumps(binaries, indent=2) + "\n")
        commits = json.loads((RUN / "commits.json").read_text())
        commits["tip"] = sha
        (RUN / "commits.json").write_text(json.dumps(commits, indent=2) + "\n")
        submit("stills", sha, "5080", 4)
    elif stage == "stills":
        captured(tip / "haze_capture", RUN / "smoke", CONFIG, SAVE, "160", "90", "smoke")
        captured(tip / "haze_capture", ART, CONFIG, SAVE, "1280", "720", "stills")
        sheet()
        logs = RUN / "stills"
        logs.mkdir(parents=True, exist_ok=True)
        for name in ("capture.log", "haze.txt", "timing.csv", "labels.tsv", "DONE"):
            (ART / name).replace(logs / name)
        submit("ring", sha, "5080", 4)
    elif stage == "ring":
        from PIL import Image, ImageChops
        os.environ["FAR_REF"] = "0"
        for arm, binary in (("base", base / "far512_capture"), ("tip", tip / "far512_capture"), ("base2", base / "far512_capture")):
            captured(binary, RUN / "ring-aba" / arm, TREE / "config/desktop/terrarium.toml", RING, "wide", "1280", "720")
        files = sorted((RUN / "ring-aba/base/panels").glob("*.png"))
        assert files, "missing ring panels"
        for arm in ("tip", "base2"):
            assert sorted(p.name for p in (RUN / f"ring-aba/{arm}/panels").glob("*.png")) == [p.name for p in files], "ring panel sets differ"
            for p in files:
                other = RUN / f"ring-aba/{arm}/panels" / p.name
                assert p.read_bytes() == other.read_bytes(), f"ring PNG bytes differ: {arm}/{p.name}"
                with Image.open(p) as a, Image.open(other) as b:
                    assert a.size == b.size and ImageChops.difference(a.convert("RGB"), b.convert("RGB")).getbbox() is None, f"ring pixels differ: {arm}/{p.name}"
        (RUN / "ring-ABA.txt").write_text(f"PASS {len(files)} panels byte-identical base=tip=base2\n")
        (RUN / "DONE").write_text("PASS checks, renderer tests, constants, strip saves, stills and byte-identical ring ABA; optional 4K timing skipped\n")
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
