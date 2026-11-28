#!/usr/bin/env python3
"""STEP3-MEASURE: the far-zoom A/B and the step 3 films, on the hosted path (step3_film), RTX 5090.

    python3 scripts/render-bench/step3-film.py build|ready|run OUT [--short] [--only a,b]

The A/B changes the existing knob only, `[light] shade_cap_plants_under_px` (plant cells whose
face texel spans fewer 1080p reference pixels than it shade as one box; 0, today's default,
is full detail), in a copy of the app's terrarium.toml: the settled near and far stills of
each and the same far orbit (world paused) timed at 3840x2160, OUT/ab/farzoom.json. The films
are real-time 60 fps at 1920x1080 (step3_film), labelled in a header band above the picture,
in FILM_DIR (STEP3_FILM_DIR overrides it); OUT/films.json says what each held. `--short`
(the proof): small sizes and seconds. No default changes: the A/B config is a private copy.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
SAVE = Path("/home/wrysk/wryskware/cubarium/runs/saves/world5-67153")
FILM_DIR = Path(os.environ.get("STEP3_FILM_DIR", "/home/wrysk/wryskware/cubarium/art/gen/runs/step3-film-2026-11-27"))
CONFIG = "config/desktop/terrarium.toml"
ONE_BOX_PX = 1.0
FONT = "/usr/share/fonts/noto/NotoSans-Regular.ttf"
ENV = dict(os.environ, MESA_VK_DEVICE_SELECT="10de:2b85!", CUBARIUM_GPU="5090")
BIN = ROOT / "target/release/examples"

# name: (scene, camera, extra args, config arm, label)
FILMS = {
    "threshold-full": ("zoom", "near", [], "full", "Full plant detail (today's default): orbit and zoom out, world paused"),
    "threshold-onebox": ("zoom", "near", [], "onebox", f"One-box plant shading below {ONE_BOX_PX:g} px (1080p reference): the same orbit and zoom"),
    "forest-close-orbit": ("orbit", "near", ["--run"], "full", "Close forest, orbit, world running at speed 1"),
    "forest-distant-orbit": ("orbit", "far", ["--run"], "full", "Distant forest (the whole world), orbit, world running at speed 1"),
    # The cave scene finds its own camera inside the cave (step3_film's cave_shot).
    "cave-lit-sway": ("cave", "cave", ["--run"], "full", "Lit cave (roofed glowcaps), inside, a slow sway, world running at speed 1"),
    "underwater-plants-orbit": ("orbit", "submerged", ["--run"], "full", "Underwater plants, orbit, world running at speed 1"),
    "plan-view-fade": ("plan", "near", [], "full", "Plan view fades in at 1 s and out at the middle, world paused"),
    "animals-downpour-start": ("downpour", "animals", [], "full", "Animals while a downpour starts at 1 s, speed 1"),
}


def primary():
    common = subprocess.check_output(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], cwd=ROOT, text=True)
    return Path(common.strip()).parent


def build(out):
    with (out / "build.log").open("w") as log:
        subprocess.run(["cargo", "build", "--release", "-p", "cubarium", "--features", "rtx",
                        "--example", "step3_film", "--example", "hosted_capture"], cwd=ROOT, stdout=log, stderr=subprocess.STDOUT, check=True)
    (out / "source-commit").write_text(subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True))


def ready(out):
    for f in (BIN / "step3_film", BIN / "hosted_capture", SAVE, Path(FONT)):
        if not f.exists():
            raise RuntimeError(f"missing {f}")
    if not shutil.which("ffmpeg"):
        raise RuntimeError("ffmpeg missing")


def fixture(out):
    """The app's inputs as the main checkout has them: its art (the fine and building models,
    ignored by git), this tree's assets and config; the job's writes stay in OUT."""
    f = out / "fixture"
    f.mkdir(exist_ok=True)
    for name, source in (("art", primary() / "art"), ("assets", ROOT / "assets"), ("config", ROOT / "config")):
        if not (f / name).exists():
            (f / name).symlink_to(source, target_is_directory=True)
    text = (ROOT / CONFIG).read_text()
    if "[light]" in text:
        raise RuntimeError(f"{CONFIG} already has a [light] table; the A/B copy would need merging")
    onebox = out / "onebox.toml"
    onebox.write_text(text + f"\n# STEP3-MEASURE A/B only (never a default)\n[light]\nshade_cap_plants_under_px = {ONE_BOX_PX}\n")
    configs = {"full": CONFIG, "onebox": str(onebox)}
    scenes = out / "scenes.json"
    with scenes.open("w") as stream:
        subprocess.run([BIN / "hosted_capture", "--scenes", "--save", SAVE], cwd=f, stdout=stream, check=True)
    return f, configs, scenes


def film(f, scenes, out, scene, camera, config, size, settle, seconds, extra):
    out.mkdir(parents=True, exist_ok=True)
    command = [ROOT / "scripts/run-study.py", "--slot", "0", "--", BIN / "step3_film", "--save", SAVE, "--shots", scenes,
               "--scene", scene, "--camera", camera, "--zoom-to", "far", "--out", out, "--config", config,
               "--width", size[0], "--height", size[1], "--fine", "--settle", settle, "--seconds", seconds, *extra]
    with (out / "run.log").open("w") as log:
        subprocess.run(["timeout", "--kill-after=10", "600", *map(str, command)], cwd=f, env=ENV, stdout=log, stderr=subprocess.STDOUT, check=True)
    result = json.loads((out / "film.json").read_text())
    if "5090" not in result["device"]:
        raise RuntimeError(f"step3_film ran on {result['device']}")
    return result


def label(path, text):
    path.write_text(text)
    return path


LABEL_PX = 64  # the label's text height, pixels (twice the first films' 32)


def wrap(text, chars):
    """`text` in lines of at most `chars` characters, broken at spaces."""
    lines, line = [], ""
    for word in text.split():
        if line and len(line) + 1 + len(word) > chars:
            lines.append(line)
            line = word
        else:
            line = f"{line} {word}".strip()
    return lines + ([line] if line else [])


def encode(raws, labels, dest, still=False):
    """One film, or two side by side, with each label in a band above its picture. The
    label is LABEL_PX high, wrapped to its own panel's width; the band holds the longest."""
    inputs = []
    for r in raws:
        inputs += ["-i", str(r)]
    # About 0.55 em a character in Noto Sans; 24 px margins each side.
    panel = int(subprocess.check_output(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width",
                                         "-of", "csv=p=0", str(raws[0])], text=True).split()[0])
    chars = max(8, int((panel - 48) / (0.55 * LABEL_PX)))
    wrapped = []
    for l in labels:
        w = l.with_suffix(".wrapped.txt")
        lines = wrap(l.read_text(), chars)
        w.write_text("\n".join(lines))
        wrapped.append((w, len(lines)))
    spacing = LABEL_PX // 4
    lines = max(n for _, n in wrapped)
    band = lines * int(LABEL_PX * 1.2) + (lines - 1) * spacing + LABEL_PX
    band += band % 2  # yuv444p needs no even size, but keep the picture's parity
    pad = f"pad=iw:ih+{band}:0:{band}:color=0x101020"
    draws = [f"drawtext=fontfile={FONT}:textfile={w}:fontcolor=white:fontsize={LABEL_PX}:line_spacing={spacing}:"
             f"x=24+{i}*w/{len(raws)}:y=({band}-th)/2"
             for i, (w, _) in enumerate(wrapped)]
    graph = ("[0][1]hstack=inputs=2," if len(raws) == 2 else "[0]") + pad + "," + ",".join(draws) + "[v]"
    codec = [] if still else ["-c:v", "libx264", "-preset", "slow", "-crf", "12", "-pix_fmt", "yuv444p", "-r", "60"]
    subprocess.run(["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", *inputs, "-filter_complex", graph, "-map", "[v]",
                    *(["-frames:v", "1"] if still else []), *codec, str(dest)], check=True)


def compare(a, b):
    import numpy as np
    from PIL import Image
    x = np.asarray(Image.open(a).convert("RGB"), dtype=np.int16)
    y = np.asarray(Image.open(b).convert("RGB"), dtype=np.int16)
    d = np.abs(x - y)
    return {"mean_abs_255": float(d.mean()), "p99_abs_255": float(np.percentile(d, 99)), "max_abs_255": int(d.max()),
            "pixels_changed_fraction": float((d.max(axis=2) > 0).mean())}


def run(out, short, only):
    f, configs, scenes = fixture(out)
    settle, seconds = ("15", "4") if short else ("40", "20")
    films_dir = FILM_DIR
    films_dir.mkdir(parents=True, exist_ok=True)
    labels = out / "labels"
    labels.mkdir(exist_ok=True)
    report = {"films": {}, "film_dir": str(films_dir), "size": None}
    # The A/B: stills and the timed far orbit at 4K, each setting its own process.
    if not only or "ab" in only:
        size = ("960", "540") if short else ("3840", "2160")
        ab = {}
        for arm, config in configs.items():
            ab[arm] = film(f, scenes, out / "ab" / arm, "still-ab", "near", config, size, settle, "8" if short else "30", [])
        farzoom = {"one_box_under_px_1080p": ONE_BOX_PX, "size": list(map(int, size)), "camera_near": "near", "camera_far": "far",
                   "world": "paused", "timed_orbit_s": float("8" if short else "30"), "arms": {}}
        for arm, r in ab.items():
            p = r["presenter"]
            farzoom["arms"][arm] = {"free_frames": p["free_frames"], "frames_per_s": r["frames_per_s"],
                                   "frame_gpu_ms": p["free_gpu_ms_per_frame"],
                                   **{k: p["passes_ms_per_frame"][k] for k in ("free_plants", "free_shade", "free_extra", "free_primary", "free_raster")}}
        farzoom["near_still_full_vs_onebox"] = compare(out / "ab/full/near.png", out / "ab/onebox/near.png")
        farzoom["far_still_full_vs_onebox"] = compare(out / "ab/full/far.png", out / "ab/onebox/far.png")
        farzoom["shade_jobs_or_queries"] = None  # no counter on the plant pass's shade work; absent, not zero
        (out / "ab" / "farzoom.json").write_text(json.dumps(farzoom, indent=2) + "\n")
        tag = "small" if short else "4k"
        for which in ("near", "far"):
            encode([out / "ab/full" / f"{which}.png", out / "ab/onebox" / f"{which}.png"],
                   [label(labels / f"{which}-full.txt", f"{which.capitalize()}: full plant detail (today's default)"),
                    label(labels / f"{which}-onebox.txt", f"{which.capitalize()}: one-box below {ONE_BOX_PX:g} px (1080p reference)")],
                   films_dir / f"farzoom-{which}-still-full-vs-onebox-{tag}.png", still=True)
    size = ("640", "360") if short else ("1920", "1080")
    report["size"] = list(map(int, size))
    done = {}
    for name, (scene, camera, extra, arm, text) in FILMS.items():
        if only and name not in only:
            continue
        r = film(f, scenes, out / "films" / name, scene, camera, configs[arm], size, settle, seconds, extra)
        done[name] = r
        report["films"][name] = {k: r[k] for k in ("scene", "camera", "running", "seconds", "frames", "frames_per_s", "film_frames_60fps", "notes")}
        report["films"][name]["config"] = arm
        if not name.startswith("threshold-"):
            dest = films_dir / f"{name}-{size[1]}p.mp4"
            encode([out / "films" / name / "film-raw.mp4"], [label(labels / f"{name}.txt", f"{text}  ({r['frames_per_s']:.0f} new frames/s held)")], dest)
            report["films"][name]["mp4"] = str(dest)
    if "threshold-full" in done and "threshold-onebox" in done:
        dest = films_dir / f"threshold-orbit-zoom-full-vs-onebox-{size[1]}p.mp4"
        encode([out / "films/threshold-full/film-raw.mp4", out / "films/threshold-onebox/film-raw.mp4"],
               [label(labels / "t-full.txt", FILMS["threshold-full"][4]), label(labels / "t-onebox.txt", FILMS["threshold-onebox"][4])], dest)
        report["films"]["threshold-full"]["mp4"] = report["films"]["threshold-onebox"]["mp4"] = str(dest)
    report["not_filmed"] = {"paused-building-model-switch": "World 5 has no colony, so no standing buildings to switch "
                            "(no save on this machine holds one); needs a colony world"}
    (out / "films.json").write_text(json.dumps(report, indent=2) + "\n")
    (out / "DONE").write_text("PASS\n")


def main():
    phase, out = sys.argv[1], Path(sys.argv[2]).resolve()
    rest = sys.argv[3:]
    short = "--short" in rest
    only = set(rest[rest.index("--only") + 1].split(",")) if "--only" in rest else set()
    out.mkdir(parents=True, exist_ok=True)
    try:
        if phase == "build":
            build(out)
        elif phase == "ready":
            ready(out)
        elif phase == "run":
            run(out, short, only)
        else:
            raise ValueError(phase)
    except Exception as error:
        (out / "FAILED").write_text(f"{phase}: {error}\n")
        raise


if __name__ == "__main__":
    main()
