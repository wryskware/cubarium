"""Compare the same hosted World 5 downpour at 4K with the traced sun on both revisions."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
BASE = "7737cf3ce"
SAVE = Path("/home/wrysk/wryskware/cubarium/runs/saves/world5-67153")
OUT = Path(sys.argv[2]).resolve()
OUT.mkdir(parents=True, exist_ok=True)
ENV = dict(os.environ, MESA_VK_DEVICE_SELECT="10de:2b85!", CUBARIUM_GPU="5090",
           CUBARIUM_PLANT_TIMES="1")
PRIMARY = Path(subprocess.check_output(["git", "rev-parse", "--path-format=absolute",
               "--git-common-dir"], cwd=ROOT, text=True).strip()).parent


def edit(path, old, new):
    source = path.read_text()
    if source.count(old) != 1:
        raise RuntimeError(f"Measurement hook no longer matches {path}: {old}")
    path.write_text(source.replace(old, new))


def build(arm, revision):
    # Apply identical measurement hooks to disposable sources in both arms.
    with tempfile.TemporaryDirectory(dir=OUT) as tmp:
        src = Path(tmp)
        archive = src / "source.tar"
        subprocess.run(["git", "archive", "-o", archive, revision, "Cargo.toml", "Cargo.lock",
                        "crates", "vendor", "game", "config", "assets", "scripts"], cwd=ROOT, check=True)
        subprocess.run(["tar", "-xf", archive, "-C", src], check=True)
        fonts = src / "game/fonts"
        fonts.mkdir(exist_ok=True)
        for font in (PRIMARY / "game/fonts").iterdir():
            if not (fonts / font.name).exists():
                (fonts / font.name).symlink_to(font)
        gpu = src / "crates/cubarium-gpu/src/wgpu_backend"
        edit(gpu / "life_feed.rs", "mod plant_meter;", "pub(crate) mod plant_meter;")
        edit(gpu / "render_core/plant_meter.rs", "pub(super) struct Sample", "pub(crate) struct Sample")
        compose = gpu / "world_feed/compose.rs"
        start = 'let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {\n            label: Some("feed compose"),'
        edit(compose, start, 'let sample = super::super::life_feed::plant_meter::Sample::begin(gpu, encoder, "compose");\n        ' + start)
        end = "pass.dispatch_workgroups_indirect(&c.args, 0);"
        edit(compose, end, end + "\n        drop(pass);\n        if let Some(s) = sample { s.finish(gpu,encoder,1); }")
        example = src / "crates/cubarium/examples/hosted_vram.rs"
        # The baseline predates --shadow. Use the hosted look API available in both builds.
        edit(example, "if args.fine {", 'live.host.free_edit_look(|look| {\n'
             '        look.sun = cubarium_gpu::wgpu_backend::render_core::SunPath::HardwarePlantMarch;\n'
             '    });\n    if args.fine {')
        edit(example, 'set_phase("running");', 'set_phase("running");\n        let before = live.host.stats();\n        eprintln!("LIGHT_BEGIN");')
        edit(example, 'live.session.console("p on");', '''let after = live.host.stats();
        let frames = after.pass_free_n - before.pass_free_n;
        assert!(frames > 0);
        let mean = |i: usize| (after.passes[i] - before.passes[i]) / frames as f64;
        let metric = json!({"frames":frames, "frame_gpu_ms":(after.free_gpu_ms-before.free_gpu_ms)/frames as f64,
            "terrain_shade_ms":mean(9)+mean(10), "plant_pass_ms":mean(14), "figure_pass_ms":mean(15)});
        println!("LIGHT_FRAME {metric}");
        live.session.console("p on");''')
        target = src / "target"
        target.mkdir()
        (target / ".wrysk-tree").write_text(str(src) + "\n")
        subprocess.run(["cargo", "build", "--manifest-path", src / "Cargo.toml", "-p", "cubarium",
                        "--release", "--features", "rtx", "--example", "hosted_vram"],
                       cwd=src, env=dict(ENV, CARGO_TARGET_DIR=str(target)), check=True)
        shutil.copy2(target / "release/examples/hosted_vram", OUT / arm)


def measure(arm, queries, fixture):
    mode = "lit" if queries else "no-shadow-ao"
    stem = arm + "-" + mode
    log = OUT / (stem + ".log")
    memory = OUT / (stem + ".json")
    config = (ROOT / "config/desktop/terrarium-wide.toml" if queries else OUT / "no-shadow-ao.toml")
    command = [ROOT / "scripts/run-study.py", "--slot", "0", "--", OUT / arm, "--save", SAVE,
               "--config", config, "--width", "3840", "--height", "2160", "--fine",
               "--settle", "20", "--run", "30", "--out", memory]
    with log.open("w") as stream:
        subprocess.run(command, cwd=fixture, env=ENV, stdout=stream, stderr=subprocess.STDOUT, check=True)
    measured = json.loads(memory.read_text())
    if "5090" not in measured["device"]:
        raise RuntimeError(measured["device"])
    data = {"device": measured["device"], "peak_reserved_mib": measured["peak_reserved_mib"],
            "peak_live_mib": measured["peak"]["live_mib"]}
    active = False
    frames = set()
    samples = []
    gpu = {"occupancy": [], "resolve": [], "compose": []}
    for line in log.read_text().splitlines():
        if line == "LIGHT_BEGIN":
            active = True
        elif line.startswith("LIGHT_FRAME "):
            data.update(json.loads(line.split(" ", 1)[1]))
            active = False
        elif active and line.startswith("PLANT_FRAME "):
            frames.add(int(line.split()[1]))
        elif line.startswith("PLANT_GPU "):
            _, stage, ms, items, frame = line.split()
            if stage in gpu:
                samples.append((int(frame), stage, float(ms), int(items)))
    # Readback callbacks can land after a phase boundary.
    for frame, stage, ms, items in samples:
        if frame in frames:
            gpu[stage].append((ms, items))
    if "frames" not in data or not gpu["compose"] or (arm == "step3-light" and not (gpu["occupancy"] and gpu["resolve"])):
        raise RuntimeError(f"Missing measurements in {log}")
    for stage, values in gpu.items():
        data[stage] = {"submissions":len(values), "items":sum(n for _, n in values),
                       "gpu_ms_per_hosted_frame":sum(ms for ms, _ in values) / data["frames"]}
    return data


def main():
    tip = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    arms = {"main":BASE, "step3-light":tip}
    if sys.argv[1] == "build":
        for arm, revision in arms.items():
            build(arm, revision)
        (OUT / "revisions.json").write_text(json.dumps(arms))
    elif sys.argv[1] == "ready":
        assert SAVE.is_dir() and all((OUT / arm).is_file() for arm in arms)
    elif sys.argv[1] == "run":
        fixture = OUT / "fixture"
        fixture.mkdir(exist_ok=True)
        for name, source in (("art", PRIMARY / "art"), ("assets", ROOT / "assets"), ("config", ROOT / "config")):
            if not (fixture / name).exists():
                (fixture / name).symlink_to(source, target_is_directory=True)
        cfg = (ROOT / "config/desktop/terrarium-wide.toml").read_text()
        assert "[light]" not in cfg
        (OUT / "no-shadow-ao.toml").write_text(cfg + "\n[light]\nshadows = false\nao = 0.0\n")
        results = {}
        for arm in arms:
            lit = measure(arm, True, fixture)
            unshaded = measure(arm, False, fixture)
            # Differential estimate for sun + AO in the same terrain shading passes.
            results[arm] = {"lit":lit, "no_shadow_ao":unshaded,
                            "terrain_light_query_delta_ms":lit["terrain_shade_ms"] - unshaded["terrain_shade_ms"]}
        (OUT / "timings.json").write_text(json.dumps(results, indent=2) + "\n")
    else:
        raise ValueError(sys.argv[1])


if __name__ == "__main__":
    main()
