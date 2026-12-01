"""STEP4-MEASURE: one counted frame and the pass split of the hosted World 5 downpour at 4K, per arm.

The lighting bench of step 3 (`step3-light-world5.py`) on one revision, with the counts render
step 4 needs (STEP4-SCOPE section 5, "What could not be measured"). Arms on the same camera
(the `hosted_vram` run: speed 1, a downpour, the camera orbiting 12 degrees a second):

- `lit`: the app's look and sun (`SunPath::HardwarePlantMarch`);
- `no_shadow`: `[light] shadows = false` alone (the sun march compiled out);
- `no_ao`: `[light] ao = 0.0` alone (the AO crease compiled out, `voxel.rs` `ao > 0`);
- `terrain_sun`: the app's look with the timing-only terrain sun (`--sun terrain`:
  plants, logs and interim animals cast no shade), against `lit` the plant march's price.

Each arm prints one `LIGHT_FRAME` line (`hosted_vram --light-frame`): the free passes' mean GPU
ms over the run (the plant pass split into visibility, cull, plan, jobs and shade), and one
counted frame after the timed ones (texels, listed pixels, sun queries by pass, probes and
probes lost, plant fragments run and written, samples and those behind terrain, texels), and
whether a counted frame just before the timed window traced its sun in hardware
(`hardware_sun_before`): a sun arm must trace in both, so none of its timed frames marched.

    python3 step4-light-world5.py build OUT   # CPU: the example from HEAD, into OUT
    python3 step4-light-world5.py ready OUT   # the save and the binary are there
    python3 step4-light-world5.py run OUT     # GPU: every arm, then reduce
    python3 step4-light-world5.py reduce OUT  # OUT/*.log -> OUT/light.json (no GPU)
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
SAVE = Path("/home/wrysk/wryskware/cubarium/runs/saves/world5-67153")
ENV = dict(os.environ, MESA_VK_DEVICE_SELECT="10de:2b85!", CUBARIUM_GPU="5090")
BINARY = "hosted_vram"
# The picture's size, `WIDTHxHEIGHT`; 4K unless `STEP4_LIGHT_SIZE` names another (the owner plays at 1440p).
WIDTH, HEIGHT = os.environ.get("STEP4_LIGHT_SIZE", "3840x2160").split("x")
# Arm: (extra [light] lines for a private config copy, hosted_vram flags, settle s). The
# app's hardware sun is compiled off the frame path and arrives well after the first frame
# (a 5 s settle at 720p still marched, 2026-11-29); the terrain sun's passes then compile on
# its first frame. The settles cover both; `reduce` refuses a sun arm that did not trace.
ARMS = {
    "lit": ("", [], 60),
    "no_shadow": ("shadows = false\n", [], 60),
    "no_ao": ("ao = 0.0\n", [], 60),
    "terrain_sun": ("", ["--sun", "terrain"], 90),
}
TRACED = ("lit", "no_ao", "terrain_sun")


def primary():
    common = subprocess.check_output(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"],
                                     cwd=ROOT, text=True).strip()
    return Path(common).parent


def build(out):
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        src = Path(tmp)
        archive = src / "source.tar"
        subprocess.run(["git", "archive", "-o", archive, revision, "Cargo.toml", "Cargo.lock",
                        "crates", "vendor", "game", "config", "assets", "scripts"], cwd=ROOT, check=True)
        subprocess.run(["tar", "-xf", archive, "-C", src], check=True)
        fonts = src / "game/fonts"
        fonts.mkdir(exist_ok=True)
        for font in (primary() / "game/fonts").iterdir():
            if not (fonts / font.name).exists():
                (fonts / font.name).symlink_to(font)
        target = src / "target"
        target.mkdir()
        (target / ".wrysk-tree").write_text(str(src) + "\n")
        subprocess.run(["cargo", "build", "--manifest-path", src / "Cargo.toml", "-p", "cubarium",
                        "--release", "--features", "rtx", "--example", BINARY],
                       cwd=src, env=dict(ENV, CARGO_TARGET_DIR=str(target)), check=True)
        shutil.copy2(target / "release/examples" / BINARY, out / BINARY)
    (out / "revision.json").write_text(json.dumps({"revision": revision}) + "\n")


def configs(out):
    base = (ROOT / "config/desktop/terrarium-wide.toml").read_text()
    assert "[light]" not in base, "the desktop config gained a [light] table: merge the arms' lines into it"
    paths = {}
    for arm, (light, _, _) in ARMS.items():
        path = out / f"{arm}.toml"
        path.write_text(base + (f"\n[light]\n{light}" if light else ""))
        paths[arm] = path
    return paths


def measure(out, arm, config, fixture):
    _, flags, settle = ARMS[arm]
    log = out / f"{arm}.log"
    memory = out / f"{arm}.json"
    command = [ROOT / "scripts/run-study.py", "--slot", "0", "--", out / BINARY, "--save", SAVE,
               "--config", config, "--width", WIDTH, "--height", HEIGHT, "--fine",
               "--settle", str(settle), "--run", "30", "--light-frame", "--out", memory, *flags]
    with log.open("w") as stream:
        subprocess.run(command, cwd=fixture, env=ENV, stdout=stream, stderr=subprocess.STDOUT, check=True)


def light_line(log):
    found = [line.split(" ", 1)[1] for line in log.read_text().splitlines() if line.startswith("LIGHT_FRAME ")]
    if len(found) != 1:
        raise RuntimeError(f"{log}: expected one LIGHT_FRAME line, found {len(found)}")
    return json.loads(found[0])


def share(part, whole):
    return part / whole if whole else None


def derived(c):
    """The ratios the step 4 design asks for, from one counted frame."""
    suns = c["shade_suns"] + c["extra_suns"] + c["plant_suns"]
    return {
        "sun_queries": suns,
        "terrain_suns_per_texel": share(c["shade_suns"] + c["extra_suns"], c["main"] + c["other"]),
        "probes_lost_share": share(c["probes_lost"], c["probes"]),
        "plant_frags_written_share": share(c["plant_written"], c["plant_frags"]),
        "plant_frags_per_sample": share(c["plant_frags"], c["plant_samples"]),
        "plant_hidden_share": share(c["plant_hidden"], c["plant_samples"]),
        "plant_samples_per_texel": share(c["plant_samples"], c["plant_texels"]),
    }


def reduce(out):
    results = {}
    for arm in ARMS:
        log = out / f"{arm}.log"
        if not log.is_file():
            continue
        data = light_line(log)
        if data["counts"]["main"] == 0:
            raise RuntimeError(f"{log}: the counted frame shaded no texel (a frame before the core?)")
        # Both flags must be the JSON boolean true the example writes: a string ("false"),
        # a number or null proves nothing, and a truthiness test would read "false" as true.
        if arm in TRACED and data["counts"].get("hardware_sun") is not True:
            raise RuntimeError(f"{log}: the counted frame marched its sun: the hardware sun was not ready")
        # The counted frame after the run alone would accept an arm whose hardware sun came
        # up mid-run (its means part march, part trace); the one before the window opens
        # proves the whole window traced (once up, the hardware sun stays).
        if arm in TRACED and data.get("hardware_sun_before") is not True:
            raise RuntimeError(f"{log}: the sun marched as the timed run began: the hardware sun came up mid-run")
        memory = out / f"{arm}.json"
        if memory.is_file():
            m = json.loads(memory.read_text())
            if "5090" not in m["device"]:
                raise RuntimeError(f"{memory}: not the 5090: {m['device']}")
            data["device"] = m["device"]
            data["peak_live_mib"] = m["peak"]["live_mib"]
        data["derived"] = derived(data["counts"])
        results[arm] = data
    if "lit" not in results:
        raise RuntimeError(f"no lit arm in {out}")
    lit = results["lit"]
    # Each arm's price: what the lit frame spends that the arm does not (ms, per pass).
    deltas = {}
    for arm, data in results.items():
        if arm == "lit":
            continue
        deltas[arm] = {k: lit["passes"][k] - data["passes"][k] for k in lit["passes"] if k in data["passes"]}
        deltas[arm]["frame_gpu_ms"] = lit["frame_gpu_ms"] - data["frame_gpu_ms"]
    summary = {"arms": results, "lit_minus_arm_ms": deltas}
    (out / "light.json").write_text(json.dumps(summary, indent=2) + "\n")
    return summary


def main():
    out = Path(sys.argv[2]).resolve()
    out.mkdir(parents=True, exist_ok=True)
    stage = sys.argv[1]
    if stage == "build":
        build(out)
    elif stage == "ready":
        assert SAVE.is_dir() and (out / BINARY).is_file()
    elif stage == "run":
        fixture = out / "fixture"
        fixture.mkdir(exist_ok=True)
        for name, source in (("art", primary() / "art"), ("assets", ROOT / "assets"), ("config", ROOT / "config")):
            if not (fixture / name).exists():
                (fixture / name).symlink_to(source, target_is_directory=True)
        paths = configs(out)
        for arm in ARMS:
            measure(out, arm, paths[arm], fixture)
        reduce(out)
    elif stage == "reduce":
        reduce(out)
    else:
        raise ValueError(stage)


if __name__ == "__main__":
    main()
