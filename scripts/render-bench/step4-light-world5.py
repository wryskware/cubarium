"""STEP4-MEASURE: one counted frame and the pass split of the hosted World 5 downpour at 4K, per arm.

The lighting bench of step 3 (`step3-light-world5.py`) on one revision, with the counts render
step 4 needs (STEP4-SCOPE section 5, "What could not be measured"). Arms on the same camera
(the `hosted_vram` run: speed 1, a downpour, the camera orbiting 12 degrees a second):

- `lit`: the historical full-size four-sample frame with traced sun;
- `no_shadow`: `[light] shadows = false` alone (the sun march compiled out);
- `no_ao`: `[light] ao = 0.0` alone (the AO crease compiled out, `voxel.rs` `ao > 0`);
- `terrain_sun`: the app's look with the timing-only terrain sun (`--sun terrain`:
  plants, logs and interim animals cast no shade), against `lit` the plant march's price.

Each arm prints one `LIGHT_FRAME` line (`hosted_vram --light-frame`): the free passes' mean GPU
ms over the run (the plant pass split into visibility, cull, plan, jobs and shade), and one
counted frame after the timed ones (texels, listed pixels, sun queries by pass, probes and
probes lost, cell fragments run and written, all plant samples and those behind terrain, texels), and
whether a counted frame just before the timed window traced its sun in hardware
(`hardware_sun_before`): a sun arm must trace in both, so none of its timed frames marched.

    python3 step4-light-world5.py build OUT   # CPU: the example from HEAD, into OUT
    python3 step4-light-world5.py ready OUT   # the save and the binary are there
    python3 step4-light-world5.py run OUT     # GPU: the selected arms, then reduce
    python3 step4-light-world5.py reduce OUT  # OUT/*.log -> OUT/light.json (no GPU)

Run and reduce accept `--arms a,b,c` or `STEP4_LIGHT_ARMS`. The four arms above are the default.
Arms use indexed plant quads by default. Names containing `_non_indexed` select the old draw.
Compare `one_sample_map_merged` (walk at every vine), `_no_vine_depth` (omit the blocker),
`_figure_walk` (walk in the raster fragments), `_masked_inline` (projected figure bounds),
`_masked_compact` (compact those queries into the one-sample extra pass),
`_feedback` (reproject requested tiles and resolve misses in the figure raster), and
`one_sample_map` (compact queries under the posed cells and fine faces drawn this frame).
`_fixed_bias` and `_no_footprint` each change one feature of the merged arm.
`taa_quality_map` keeps the two-frame comparison. `app_default` takes no look switches;
`app_default_render_levels` is it with the fine levels picked by the render target's pixels
(`CUBARIUM_LEVELS_BY=render`, the pick before RESOLVE-LEVELS).

PLANT-WHY: the `pw_*` arms are probes of what bounds the plant passes (`ARM_ENV`, read by the
binary from `CUBARIUM_PLANT_WHY`; `render_core::plant_why` says what each changes). `run
--rounds N` runs the arms in N interleaved rounds (OUT/round1 .. roundN, every other round
reversed), reduces each and writes OUT/rounds.json (each arm's medians over the rounds);
`python3 step4-light-world5.py rounds OUT --arms ...` reduces round directories filled one arm
at a time and writes the same.

BENCH-DIST: `STEP4_LIGHT_DISTANCE` (voxels) runs every arm with the free camera that far from
its focus (`hosted_vram --orbit-distance`); unset, the view the host opens with. CAM-ZOOM moved
World 5's opening distance from 947 voxels to 139, so `STEP4_LIGHT_DISTANCE=947` measures the
view older numbers were taken at. light.json records it (`orbit_distance`) and each arm's
reported distance (`distances`: used, opening, asked, and the ground clearance's eye lift).

The card is the RTX 5090 unless `STEP4_LIGHT_GPU` names another lane (`CARDS`). Off the desktop
(BASE-3070: the RTX 3070 in wardian, a labd ssh lane that cannot build) labd builds the binary
and stages it, the save and a tree holding `scripts/`, `config/`, `assets/` and the art the app
reads; `ready` and `run` take them by flag (`--binary`, `--save`, `--fixture`), and `run` can
lengthen the settles (`--settle-factor`), keep a marched sun as a reported fact rather than a
refusal (`--allow-march`), go on past an arm that died (`--keep-going`) and keep `nvidia-smi`
before and after each arm (`--gpu-snapshots`). Without flags every stage runs as before.
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
SAVE = Path("/home/wrysk/wryskware/cubarium/runs/saves/world5-67153")
# The cards the bench may open, by labd lane: the device selector and the `CUBARIUM_GPU` name
# (a substring of the adapter's). Never the RTX 5080: it is the owner's display card.
CARDS = {"5090": "10de:2b85!", "3070": "10de:2484!"}


def card_env(environ):
    """(card, the environment every command runs with): the RTX 5090 unless `STEP4_LIGHT_GPU`
    names another card of `CARDS`; its selector and name replace whatever the caller set."""
    card = environ.get("STEP4_LIGHT_GPU") or "5090"
    if card not in CARDS:
        raise ValueError(f"STEP4_LIGHT_GPU={card!r}: the bench opens only {', '.join(CARDS)}")
    return card, dict(environ, MESA_VK_DEVICE_SELECT=CARDS[card], CUBARIUM_GPU=card)


CARD, ENV = card_env(os.environ)
BINARY = "hosted_vram"


def orbit_distance(environ=None):
    """BENCH-DIST: `STEP4_LIGHT_DISTANCE` as a float (voxels), or None when unset or empty
    (the opening view). Read when used, so a caller's environment at that moment rules."""
    raw = (os.environ if environ is None else environ).get("STEP4_LIGHT_DISTANCE", "").strip()
    if not raw:
        return None
    value = float(raw)
    if not value > 0 or value == float("inf"):
        raise ValueError(f"STEP4_LIGHT_DISTANCE={raw!r}: a positive number of voxels")
    return value
# The picture's size, `WIDTHxHEIGHT`; 4K unless `STEP4_LIGHT_SIZE` names another (the owner plays at 1440p).
WIDTH, HEIGHT = os.environ.get("STEP4_LIGHT_SIZE", "3840x2160").split("x")
# Arm: (extra TOML lines by table for a private config copy, hosted_vram flags, settle s). The
# app's hardware sun is compiled off the frame path and arrives well after the first frame
# (a 5 s settle at 720p still marched, 2026-11-29); the terrain sun's passes then compile on
# its first frame. The settles cover both; `reduce` refuses a sun arm that did not trace.
DEFAULT_ARMS = ("lit", "no_shadow", "no_ao", "terrain_sun")
DEFAULT_FLAGS = ("--fine", "--shadow", "traced")
MAP_FLAGS = ("--fine", "--shadow", "map_all_cached_filtered")
TERRAIN_FLAGS = ("--fine", "--sun", "terrain")
PLANTS_1X = {"plants": ("supersample = 1",)}
PLANT_BOX_LIGHT = "shade_cap_plants_under_px = 1000"
TERRAIN_CAP = "shade_cap_under_px = 1000"
RELAXED = {**PLANTS_1X, "light": (PLANT_BOX_LIGHT, TERRAIN_CAP)}
ARMS = {
    **{name: ({}, ("--fine", "--shadow", name), 90)
       for base in ("map_plants", "map_all") for shape in ("", "_coarse")
       for size in ("", "_1024") for name in (base + shape + size,)},
    **{name: ({}, ("--fine", "--shadow", name), 90)
       for name in ("map_all_cached", "map_all_cached_ground", "map_all_cached_filtered")},
    "lit": ({}, DEFAULT_FLAGS, 60),
    # TAA-2: one sample a pixel with the temporal resolve (one scene draw). Its knobs change
    # no work, so one arm (and its cached-sun twin) times every setting.
    "taa": (PLANTS_1X, (*DEFAULT_FLAGS, "--taa"), 60),
    "taa_map": (PLANTS_1X, (*MAP_FLAGS, "--taa"), 90),
    **{f"taa_{name}_map": ({**PLANTS_1X, "light": (f"taa_render_ratio = {ratio}",)},
        (*MAP_FLAGS, "--taa"), 90)
       for name, ratio in (("quality", 1.5), ("performance", 2.0))},
    # FAR-COVER-2: the far level of the plant cells on the quality arm, at handovers of 1.5, 2
    # and 3 render pixels of a voxel's edge. Unqualified arms use the indexed default.
    # Explicit indexed arms remain available for existing bench invocations.
    **{f"taa_quality_map{quads}{far}": ({**PLANTS_1X, "light": ("taa_render_ratio = 1.5",)},
        (*MAP_FLAGS, "--taa", *quad_flags, *far_flags), 90)
       for quads, quad_flags in (("", ()), ("_indexed", ("--indexed-plant-quads",)),
                                 ("_non_indexed", ("--non-indexed-plant-quads",)))
       for far, far_flags in (("", ()), ("_far1.5", ("--far-cover", "1.5")), ("_far2", ("--far-cover", "2")),
                              ("_far3", ("--far-cover", "3")))
       if quads or far},
    "one_sample": (PLANTS_1X, (*DEFAULT_FLAGS, "--one-sample"), 60),
    "one_sample_map_indexed": (PLANTS_1X, (*MAP_FLAGS, "--one-sample", "--indexed-plant-quads"), 90),
    "one_sample_map_non_indexed": (PLANTS_1X, (*MAP_FLAGS, "--one-sample", "--non-indexed-plant-quads"), 90),
    "one_sample_map": (PLANTS_1X, (*MAP_FLAGS, "--one-sample"), 90),
    # IMAGE-AA: a single-frame filter over the displayed picture (`light.image_aa`), on one
    # sample with the cached sun, and after native TAA-2.
    **{f"{base}_{name}_map": ({**PLANTS_1X, "light": (f"image_aa = {mode}",)},
        (*MAP_FLAGS, flag), 90)
       for base, flag in (("one_sample", "--one-sample"), ("taa", "--taa"))
       for name, mode in (("fxaa", 1), ("smaa", 2), ("smaa_surface", 3))},
    "no_shadow": ({"light": ("shadows = false",)}, DEFAULT_FLAGS, 60),
    "no_ao": ({"light": ("ao = 0.0",)}, DEFAULT_FLAGS, 60),
    "terrain_sun": ({}, TERRAIN_FLAGS, 90),
    "plants_1x": (PLANTS_1X, DEFAULT_FLAGS, 60),
    "plant_box_light": ({"light": (PLANT_BOX_LIGHT,)}, DEFAULT_FLAGS, 60),
    "terrain_cap": ({"light": (TERRAIN_CAP,)}, DEFAULT_FLAGS, 60),
    "no_fine": ({}, ("--shadow", "traced"), 60),
    "relaxed": (RELAXED, DEFAULT_FLAGS, 60),
    "relaxed_no_plant_shade": (RELAXED, TERRAIN_FLAGS, 90),
    # ONE-LIGHT: `lit` is the new default (one light under a pixel); `exact_rule` restores the
    # earlier class-aware cap; the two others end the size blend later.
    "exact_rule": ({"light": ("shade_cap_texels = 3",)}, DEFAULT_FLAGS, 60),
    "one_light_full_090": ({"light": ("one_light_full_px = 0.9",)}, DEFAULT_FLAGS, 60),
    "one_light_full_095": ({"light": ("one_light_full_px = 0.95",)}, DEFAULT_FLAGS, 60),
    # ONE-LIGHT-4: one light from each anchor (`lit` takes the configured one).
    "one_light_face": ({"light": ('one_light_anchor = "face"',)}, DEFAULT_FLAGS, 60),
    "one_light_texel": ({"light": ('one_light_anchor = "texel"',)}, DEFAULT_FLAGS, 60),
}
# PLANT-WHY: each probe uses the lit arm with one change named by `CUBARIUM_PLANT_WHY`.
# pw_no_fine skips only the grown plant draw and keeps handovers. The separate no_fine
# arm disables models globally. pw_no_coarse skips cells and far blocks. pw_no_draw skips both.
# `plants_1x` is the plant layer at one sample a pixel (the layer is supersampled, 2x2 a pixel,
# not multisampled: no resolve); `pw_3x` at 3x3 adds a third point on that line.
PLANT_WHY = ("half_stands", "tiny_prims", "depth_only", "flat_frag", "one_lap", "no_vertex_work",
             "vertex_twice", "no_witness", "no_draw", "no_coarse", "no_fine", "jobs_half", "no_sun", "jobs_list_only")
ARM_ENV = {f"pw_{probe}": {"CUBARIUM_PLANT_WHY": probe} for probe in PLANT_WHY}
# FIGURE-WHY: probes of what bounds the animal pass (`render_core::figure_why`), each the app's
# look with ONE change, named to the binary by `CUBARIUM_FIGURE_WHY`; none draws a right picture.
# `figure_cube` is the existing per-cube sun (`--figure-sun per-cube`: one sun answer a body cube
# from a compute pass, none asked per fragment; the fine models still march).
FIGURE_WHY = ("no_draw", "no_coarse", "no_fine", "tiny", "no_sun", "sun_dormant", "sun_twice",
              "flat_frag", "half", "vertex_twice", "split_draws", "still_uploads", "near_only")
ARM_ENV.update({f"fw_{probe}": {"CUBARIUM_FIGURE_WHY": probe} for probe in FIGURE_WHY})
ARMS.update({arm: ({}, DEFAULT_FLAGS, 60) for arm in ARM_ENV})
# Each intervention starts at the merged one-sample shader. The fixed bias keeps the
# four taps and the current map contents. The vine arms also select the matching animal pipelines.
for probe in ("merged", "no_vine_depth", "figure_walk", "masked_inline", "masked_compact", "feedback", "fixed_bias", "no_footprint"):
    arm = f"one_sample_map_{probe}"
    ARMS[arm] = ARMS["one_sample_map"]
    ARM_ENV[arm] = {"CUBARIUM_SHADE_COST": probe}
ARMS["pw_3x"] = ({"plants": ("supersample = 3",)}, DEFAULT_FLAGS, 60)
ARMS["figure_cube"] = ({}, (*DEFAULT_FLAGS, "--figure-sun", "per-cube"), 60)

# Freeze historical arms at the inputs they measured. Only app_default follows the viewer.
for arm, (tables, flags, settle) in ARMS.copy().items():
    if "--taa" in flags:
        light = tables.get("light", ())
        if not any(line.startswith("taa_render_ratio") for line in light):
            light += ("taa_render_ratio = 1.0",)
        tables = {**tables, "light": (*light, "taa_move_frames = 2.0")}
    elif "--one-sample" not in flags:
        flags = (*flags, "--four-samples")
    if arm == "no_fine":
        flags = (*flags, "--no-fine")
    ARMS[arm] = (tables, flags, settle)
# Paired frozen frames on the app's cached sun. Keep every other config field and
# command-line flag of each parent arm, including the quality arm's indexed quads.
for path, parent in (("default", "map_all_cached_filtered"), ("one", "one_sample_map"),
                     ("quality", "taa_quality_map_indexed")):
    tables, flags, settle = ARMS[parent]
    for label, value in (("plain", "false"), ("fine", "true")):
        ARMS[f"vine_{path}_{label}"] = (
            {**tables, "light": (*tables.get("light", ()), f"vine_fine = {value}")}, (*flags, "--frozen-vines"), settle)

ARMS["app_default"] = ({}, (), 90)
# RESOLVE-LEVELS: the app's look with the fine levels picked by the render target's pixels, as
# before they followed the output picture (fewer, coarser fine faces under Smooth below 100 %).
FOLLOWS_VIEWER = ("app_default", "app_default_render_levels")
ARMS["app_default_render_levels"] = ARMS["app_default"]
ARM_ENV["app_default_render_levels"] = {"CUBARIUM_LEVELS_BY": "render"}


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


def configs(out, arms=DEFAULT_ARMS):
    base = (ROOT / "config/desktop/terrarium-wide.toml").read_text()
    paths = {}
    for arm in arms:
        tables, _, _ = ARMS[arm]
        config = base
        for table, lines in tables.items():
            extra = "\n".join(lines) + "\n"
            header = re.search(rf"^[ \t]*\[{re.escape(table)}\][ \t]*(?:#[^\n]*)?$", config, re.MULTILINE)
            if header:
                end = header.end()
                config = config[:end] + "\n" + extra + config[end:]
            else:
                config += f"\n[{table}]\n{extra}"
        path = out / f"{arm}.toml"
        path.write_text(config)
        paths[arm] = path
    return paths


def settle_for(arm, factor=1.0):
    """The arm's settle in whole seconds, `factor` times the one `ARMS` gives (a slower card's
    pipelines and hardware sun arrive later)."""
    if not factor >= 1.0:
        raise ValueError(f"settle factor {factor}: a settle shorter than the 5090's marched there")
    return int(round(ARMS[arm][2] * factor))


def gpu_snapshot(path):
    """`nvidia-smi` as the arm starts or ends: the card's memory and every process on it (a
    screensaver or another task drawing during the timed window shows here). Best effort."""
    try:
        done = subprocess.run(["nvidia-smi"], capture_output=True, text=True, timeout=20)
        path.write_text(done.stdout + done.stderr)
    except (OSError, subprocess.SubprocessError) as error:
        path.write_text(f"nvidia-smi: {error}\n")


def measure(out, arm, config, fixture, binary=None, save=SAVE, settle_factor=1.0, keep_going=False, snapshots=False):
    """Run one arm. Returns its exit status; nonzero only with `keep_going` (written to OUT/ARM.rc
    for `reduce`), otherwise a failed arm raises as before."""
    _, flags, _ = ARMS[arm]
    log = out / f"{arm}.log"
    memory = out / f"{arm}.json"
    command = [ROOT / "scripts/run-study.py", "--slot", "0", "--", binary or out / BINARY, "--save", save,
               "--config", config, "--width", WIDTH, "--height", HEIGHT, *flags,
               "--settle", str(settle_for(arm, settle_factor)), "--run", "30", "--light-frame", "--out", memory]
    distance = orbit_distance()
    if distance is not None:
        command += ["--orbit-distance", repr(distance)]
    if snapshots:
        gpu_snapshot(out / f"{arm}.gpu-before.txt")
    env = dict(ENV)
    # Per-read instrumentation is only for the separate, untimed orbit study. Each arm
    # selects its own terrain shader even if the parent shell ran that study first.
    env.pop("CUBARIUM_SHADE_READS", None)
    env.pop("CUBARIUM_SHADE_COST", None)
    env.update(ARM_ENV.get(arm, {}))
    with log.open("w") as stream:
        done = subprocess.run(command, cwd=fixture, env=env, stdout=stream,
                              stderr=subprocess.STDOUT, check=not keep_going)
    if snapshots:
        gpu_snapshot(out / f"{arm}.gpu-after.txt")
    rc = out / f"{arm}.rc"
    if done.returncode:
        rc.write_text(f"{done.returncode}\n")
    elif rc.exists():
        rc.unlink()
    return done.returncode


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
        # Cell fragments alone over the shared layer, including far blocks and grown models.
        "cell_frags_per_plant_sample": share(c["plant_frags"], c["plant_samples"]),
        "plant_hidden_share": share(c["plant_hidden"], c["plant_samples"]),
        "plant_samples_per_texel": share(c["plant_samples"], c["plant_texels"]),
    }


def reduce(out, card=None, allow_march=False, arms=DEFAULT_ARMS):
    """OUT/*.log -> OUT/light.json. `card`: the name the device must carry (the bench's card).
    `allow_march`: a traced arm whose sun marched is kept and listed under `marched` instead of
    refused (a card that never traces in hardware still gets its numbers, plainly marked).
    An arm that `measure` recorded as failed (OUT/ARM.rc) is listed under `failed` with its
    status and the log's last lines; any other arm without its one line is still refused."""
    card = card or CARD
    results, marched, failed = {}, {}, {}
    for arm in arms:
        log = out / f"{arm}.log"
        if not log.is_file():
            continue
        rc = out / f"{arm}.rc"
        if rc.is_file():
            failed[arm] = {"rc": int(rc.read_text().strip() or 1), "tail": log.read_text(errors="replace").splitlines()[-20:]}
            continue
        data = light_line(log)
        if data["counts"]["main"] == 0:
            raise RuntimeError(f"{log}: the counted frame shaded no texel (a frame before the core?)")
        # Both flags must be the JSON boolean true the example writes: a string ("false"),
        # a number or null proves nothing, and a truthiness test would read "false" as true.
        mapped_only = any(flag.startswith("map_all") for flag in ARMS[arm][1])
        if arm in FOLLOWS_VIEWER:
            if data.get("configured_sun") not in ("map", "traced"):
                raise RuntimeError(f"{log}: missing the app's configured sun")
            mapped_only = data["configured_sun"] == "map"
        if mapped_only and (
            data["counts"].get("hardware_sun") is not False or data.get("hardware_sun_before") is not False
        ):
            raise RuntimeError(f"{log}: a mapped-only run must confirm the hardware sun was off at both ends")
        if arm != "no_shadow" and not mapped_only and data["counts"].get("hardware_sun") is not True:
            if not allow_march:
                raise RuntimeError(f"{log}: the counted frame marched its sun: the hardware sun was not ready")
            marched[arm] = "the counted frame after the run marched"
        # The counted frame after the run alone would accept an arm whose hardware sun came
        # up mid-run (its means part march, part trace); the one before the window opens
        # proves the whole window traced (once up, the hardware sun stays).
        elif arm != "no_shadow" and not mapped_only and data.get("hardware_sun_before") is not True:
            if not allow_march:
                raise RuntimeError(f"{log}: the sun marched as the timed run began: the hardware sun came up mid-run")
            marched[arm] = "the counted frame before the run marched: the window is part march, part trace"
        memory = out / f"{arm}.json"
        if memory.is_file():
            m = json.loads(memory.read_text())
            if card not in m["device"]:
                raise RuntimeError(f"{memory}: not the {card}: {m['device']}")
            data["device"] = m["device"]
            data["peak_live_mib"] = m["peak"]["live_mib"]
        data["derived"] = derived(data["counts"])
        results[arm] = data
    if "lit" in arms and "lit" not in results:
        raise RuntimeError(f"no lit arm in {out}" + (f"; failed arms: {', '.join(failed)}" if failed else ""))
    if not results and not failed:
        raise RuntimeError(f"no selected arm logs in {out}")
    # BENCH-DIST: the asked distance and what each arm reports it drew at (None: an older binary).
    summary = {"orbit_distance": orbit_distance(),
               "distances": {arm: {k: data.get(k) for k in ("distance", "opening_distance", "asked_distance", "eye_lift")}
                             for arm, data in results.items()},
               "arms": results}
    if "lit" in results:
        lit = results["lit"]
        # Each arm's price: what the lit frame spends that the arm does not (ms, per pass).
        deltas = {}
        for arm, data in results.items():
            if arm == "lit":
                continue
            deltas[arm] = {k: lit["passes"][k] - data["passes"][k] for k in lit["passes"] if k in data["passes"]}
            deltas[arm]["frame_gpu_ms"] = lit["frame_gpu_ms"] - data["frame_gpu_ms"]
        summary["lit_minus_arm_ms"] = deltas
    if marched:
        summary["marched"] = marched
    if failed:
        summary["failed"] = failed
    (out / "light.json").write_text(json.dumps(summary, indent=2) + "\n")
    return summary


def round_dirs(out):
    """OUT's round directories (`round1`, `round2`, ...), in order."""
    found = [d for d in out.iterdir() if d.is_dir() and re.fullmatch(r"round\d+", d.name)]
    return sorted(found, key=lambda d: int(d.name[5:]))


def round_order(arms, index):
    """Round `index`'s (from 0) order of `arms`: as given, reversed every other round, so a
    drift over the batch weighs on every arm alike."""
    return tuple(reversed(arms)) if index % 2 else tuple(arms)


def median(values):
    v = sorted(values)
    n = len(v)
    return v[n // 2] if n % 2 else 0.5 * (v[n // 2 - 1] + v[n // 2])


def aggregate(out, arms):
    """OUT/round*/light.json -> OUT/rounds.json: per arm its passes' and frame's median over the
    rounds it has (and their low and high), its counted frame from its first round, and the
    lit arm's medians minus each arm's."""
    rounds = [json.loads((d / "light.json").read_text()) for d in round_dirs(out) if (d / "light.json").is_file()]
    if not rounds:
        raise RuntimeError(f"no round light.json under {out}")
    summary = {"rounds": len(rounds), "arms": {}}
    for arm in arms:
        runs = [r["arms"][arm] for r in rounds if arm in r.get("arms", {})]
        if not runs:
            continue
        keys = [k for k in runs[0]["passes"] if all(k in run["passes"] for run in runs)]
        spread = lambda vs: {"median": median(vs), "low": min(vs), "high": max(vs)}
        summary["arms"][arm] = {
            "n": len(runs),
            "frame_gpu_ms": spread([run["frame_gpu_ms"] for run in runs]),
            "passes": {k: spread([run["passes"][k] for run in runs]) for k in keys},
            "counts": runs[0]["counts"],
            "derived": runs[0].get("derived"),
        }
    if "lit" in summary["arms"]:
        lit = summary["arms"]["lit"]
        summary["lit_minus_arm_ms"] = {
            arm: {**{k: lit["passes"][k]["median"] - data["passes"][k]["median"]
                     for k in lit["passes"] if k in data["passes"]},
                  "frame_gpu_ms": lit["frame_gpu_ms"]["median"] - data["frame_gpu_ms"]["median"]}
            for arm, data in summary["arms"].items() if arm != "lit"}
    (out / "rounds.json").write_text(json.dumps(summary, indent=2) + "\n")
    return summary


def arm_names(value):
    arms = tuple(name.strip() for name in value.split(","))
    for arm in arms:
        if arm not in ARMS:
            raise argparse.ArgumentTypeError(f"unknown arm {arm!r}; choose from {', '.join(ARMS)}")
    if len(set(arms)) != len(arms):
        raise argparse.ArgumentTypeError("each arm may appear only once")
    return arms


def arguments(argv):
    parser = argparse.ArgumentParser(description="the step 4 light split bench")
    parser.add_argument("stage", choices=("build", "ready", "run", "reduce", "rounds"))
    parser.add_argument("out")
    parser.add_argument("--binary", help="the hosted_vram to run (default OUT/hosted_vram, from `build`)")
    parser.add_argument("--save", default=str(SAVE), help="the World 5 save")
    parser.add_argument("--fixture", help="a tree holding art/, assets/ and config/ to run in "
                        "(default OUT/fixture, linked to this checkout's)")
    parser.add_argument("--settle-factor", type=float, default=1.0, help="every arm's settle times this (>= 1)")
    parser.add_argument("--allow-march", action="store_true", help="report a marched sun instead of refusing it")
    parser.add_argument("--keep-going", action="store_true", help="run every arm even if one dies; reduce lists it")
    parser.add_argument("--gpu-snapshots", action="store_true", help="nvidia-smi before and after each arm")
    parser.add_argument("--rounds", type=int, default=0, help="run: interleaved rounds of the arms into "
                        "OUT/roundN (each reversed from the last), then OUT/rounds.json; 0: one pass into OUT")
    parser.add_argument("--arms", type=arm_names, default=os.environ.get("STEP4_LIGHT_ARMS") or DEFAULT_ARMS,
                        help=f"comma-separated arms for run and reduce (default: {','.join(DEFAULT_ARMS)}); "
                             "arms with _non_indexed disable the default indexed plant quads")
    return parser.parse_args(argv)


def main(argv=None):
    args = arguments(sys.argv[1:] if argv is None else argv)
    out = Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    binary = Path(args.binary).resolve() if args.binary else out / BINARY
    save = Path(args.save)
    fixture = Path(args.fixture).resolve() if args.fixture else None
    settle_for(next(iter(ARMS)), args.settle_factor)   # refuse a bad factor before anything runs
    if args.stage == "build":
        build(out)
    elif args.stage == "ready":
        assert save.is_dir(), f"no save at {save}"
        assert binary.is_file(), f"no binary at {binary}"
        if fixture:
            missing = [name for name in ("art", "assets", "config") if not (fixture / name).is_dir()]
            assert not missing, f"{fixture} lacks {', '.join(missing)}"
        print(f"ready: {binary} on the {CARD} ({ENV['MESA_VK_DEVICE_SELECT']}), save {save}, {WIDTH}x{HEIGHT}")
    elif args.stage == "run":
        if fixture is None:
            fixture = out / "fixture"
            fixture.mkdir(exist_ok=True)
            for name, source in (("art", primary() / "art"), ("assets", ROOT / "assets"), ("config", ROOT / "config")):
                if not (fixture / name).exists():
                    (fixture / name).symlink_to(source, target_is_directory=True)
        if args.rounds > 0:
            for index in range(args.rounds):
                here = out / f"round{index + 1}"
                here.mkdir(exist_ok=True)
                paths = configs(here, args.arms)
                for arm in round_order(args.arms, index):
                    measure(here, arm, paths[arm], fixture, binary, save, args.settle_factor, args.keep_going, args.gpu_snapshots)
                reduce(here, allow_march=args.allow_march, arms=args.arms)
            aggregate(out, args.arms)
        else:
            paths = configs(out, args.arms)
            for arm in args.arms:
                measure(out, arm, paths[arm], fixture, binary, save, args.settle_factor, args.keep_going, args.gpu_snapshots)
            reduce(out, allow_march=args.allow_march, arms=args.arms)
    elif args.stage == "reduce":
        reduce(out, allow_march=args.allow_march, arms=args.arms)
    elif args.stage == "rounds":
        for here in round_dirs(out):
            reduce(here, allow_march=args.allow_march, arms=args.arms)
        aggregate(out, args.arms)


if __name__ == "__main__":
    main()
